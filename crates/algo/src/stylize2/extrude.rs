//! Rasterize each swept block only where it can hit, in the original cell order.

use super::{ExtrudeSpec, extrude_grid_origin, extrude_reach, level_height, read_px};
use crate::fxutil::{MAXC, ncol, subtractive, unpremul_px};
use crate::image::Image;
use crate::noise::hash01;
use crate::{Ctx, ExtrudeType};
use photocraft_geom::Rect;

const MAX_PIXELS: usize = 4_194_304;
const MAX_CELLS: i64 = 262_144;
// Beyond this, f32 pixel centres can lose enough precision to widen the sweep bounds.
const MAX_COORD: i32 = 1 << 22;

pub(super) fn blocks(src: &Image, out: Rect, ctx: &Ctx, spec: &ExtrudeSpec) -> Option<Vec<f32>> {
    if spec.kind != ExtrudeType::Blocks || src.ch == 0 || src.ch > MAXC || !spec.size.is_finite() || !spec.depth.is_finite() {
        return None;
    }
    let b = ctx.bounds;
    if [b.x0, b.y0, b.x1, b.y1, out.x0, out.y0, out.x1, out.y1].iter().any(|v| v.unsigned_abs() > MAX_COORD as u32) {
        return None;
    }
    let w = out.width() as usize;
    let count = w.checked_mul(out.height() as usize)?;
    if count > MAX_PIXELS {
        return None;
    }
    let mut heights = Vec::new();
    heights.try_reserve_exact(count).ok()?;
    heights.resize(count, (f32::NEG_INFINITY, false));
    let mut res = src.crop(out);
    let area = out.intersect(&b);
    if area.is_empty() {
        return Some(res);
    }
    let cs = spec.size.clamp(2.0, 255.0).round() as i32;
    let reach = extrude_reach(spec.depth);
    let half_diag = ((b.width() as f32).hypot(b.height() as f32) / 2.0).max(1.0);
    let k = search_range(spec, reach, half_diag, cs as f32);
    let (x0, y0) = extrude_grid_origin(b, cs);
    let (gx0, gy0) = ((area.x0 - x0).div_euclid(cs), (area.y0 - y0).div_euclid(cs));
    let (gx1, gy1) = ((area.x1 - 1 - x0).div_euclid(cs), (area.y1 - 1 - y0).div_euclid(cs));
    let (cx0, cy0) = ((gx0 - k).max(0), (gy0 - k).max(0));
    let (cx1, cy1) = ((gx1 + k).min((b.x1 - 1 - x0) / cs), (gy1 + k).min((b.y1 - 1 - y0) / cs));
    if i64::from(cx1 - cx0 + 1).checked_mul(i64::from(cy1 - cy0 + 1))? > MAX_CELLS {
        return None;
    }
    let pass = BlockPass {
        src,
        out,
        ctx,
        spec,
        b,
        origin: (x0, y0),
        area,
        cs,
        k,
        reach,
        centre: ((b.x0 + b.x1) as f32 / 2.0, (b.y0 + b.y1) as f32 / 2.0),
        half_diag,
        half: cs as f32 / 2.0,
    };
    // Ascending gy, then gx, is the tie order of every pixel's old candidate search.
    for cy in cy0..=cy1 {
        for cx in cx0..=cx1 {
            pass.paint_cell(cx, cy, &mut heights, &mut res)?;
        }
    }
    Some(res)
}

/// The constants shared by every swept block of one `blocks` call.
struct BlockPass<'a> {
    src: &'a Image,
    out: Rect,
    ctx: &'a Ctx,
    spec: &'a ExtrudeSpec,
    b: Rect,
    /// Top-left corner of grid cell (0, 0).
    origin: (i32, i32),
    area: Rect,
    cs: i32,
    k: i32,
    reach: f32,
    centre: (f32, f32),
    half_diag: f32,
    half: f32,
}

/// One cell's flat colour and where its extruded block sweeps to.
struct Block {
    r: Rect,
    cx: i32,
    m: (f32, f32),
    o: (f32, f32),
    off: f32,
    /// The edges of a solid front face along x and y ([`front_edges`]).
    front: Option<[(f32, f32); 2]>,
    h: f32,
    col: [f32; MAXC],
}

impl BlockPass<'_> {
    /// Average the (premultiplied) source over `clipped`, sampling every `step` pixels.
    fn cell_colour(&self, clipped: Rect) -> [f32; MAXC] {
        let (src, ctx, n) = (self.src, self.ctx, self.src.ch);
        let mut col = [0.0f32; MAXC];
        let mut cnt = 0.0;
        let step = (self.cs / 8).max(1) as usize;
        for yy in (clipped.y0..clipped.y1).step_by(step) {
            for xx in (clipped.x0..clipped.x1).step_by(step) {
                let a = if ctx.alpha { src.get(xx, yy, n - 1) } else { 1.0 };
                for (c, v) in col.iter_mut().enumerate().take(n) {
                    let s = src.get(xx, yy, c);
                    *v += if ctx.alpha && c < n - 1 { s * a } else { s };
                }
                cnt += 1.0;
            }
        }
        if cnt > 0.0 {
            for v in col.iter_mut().take(n) {
                *v /= cnt;
            }
        }
        unpremul_px(&mut col[..n], ctx.alpha);
        col
    }

    /// Rasterize the block of grid cell (`cx`, `cy`) over the pixels it can hit.
    fn paint_cell(&self, cx: i32, cy: i32, heights: &mut [(f32, bool)], res: &mut [f32]) -> Option<()> {
        let ((x0, y0), cs, half) = (self.origin, self.cs, self.half);
        let r = Rect::new(x0 + cx * cs, y0 + cy * cs, x0 + (cx + 1) * cs, y0 + (cy + 1) * cs);
        let clipped = r.intersect(&self.b);
        if self.spec.mask_incomplete && clipped != r {
            return Some(());
        }
        let col = self.cell_colour(clipped);
        let n = self.src.ch;
        let h = if self.spec.level_based { level_height(self.ctx, &col[..n]) } else { hash01(cx, cy, 21, self.spec.seed) };
        if !h.is_finite() {
            return None;
        }
        let (mx, my) = (r.x0 as f32 + half, r.y0 as f32 + half);
        let off = self.reach * h / self.half_diag;
        let o = ((mx - self.centre.0) * off, (my - self.centre.1) * off);
        let grow = growth(self.spec, half, off);
        // Two extra pixels conservatively cover rounding in the unchanged interval test.
        let sweep = Rect::new(
            (mx.min(mx + o.0 - grow) - half).floor() as i32 - 2,
            (my.min(my + o.1 - grow) - half).floor() as i32 - 2,
            (mx.max(mx + o.0 + grow) + half).ceil() as i32 + 2,
            (my.max(my + o.1 + grow) + half).ceil() as i32 + 2,
        )
        .intersect(&self.area);
        let front = front_edges(self.spec, (mx, my), half, self.centre, off);
        let block = Block { r, cx, m: (mx, my), o, off, front, h, col };
        for y in sweep.y0..sweep.y1 {
            let gy = (y - y0).div_euclid(cs);
            if (cy - gy).abs() > self.k {
                continue;
            }
            for x in sweep.x0..sweep.x1 {
                self.paint_pixel(&block, x, y, heights, res)?;
            }
        }
        Some(())
    }

    /// Paint pixel (`x`, `y`) if `block` covers it and what is there does not hide it ([`hides`]).
    fn paint_pixel(&self, block: &Block, x: i32, y: i32, heights: &mut [(f32, bool)], res: &mut [f32]) -> Option<()> {
        let (cs, half, n) = (self.cs, self.half, self.src.ch);
        let (mx, my) = block.m;
        let (ox, oy) = block.o;
        if (block.cx - (x - self.origin.0).div_euclid(cs)).abs() > self.k {
            return Some(());
        }
        let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
        let i = (y - self.out.y0) as usize * self.out.width() as usize + (x - self.out.x0) as usize;
        let height = heights.get_mut(i)?;
        if hides(*height, (block.h, self.spec.solid_front)) {
            return Some(());
        }
        let Some(iy) = interval(fy, my, oy, half, block.front.map(|front| front[1])) else { return Some(()) };
        let Some(ix) = interval(fx, mx, ox, half, block.front.map(|front| front[0])) else { return Some(()) };
        let (lo, hi) = (ix.0.max(iy.0), ix.1.min(iy.1));
        if lo > hi {
            return Some(());
        }
        let face = block_face(hi, ix.1 < iy.1, ox, oy);
        let shown = (block.h, self.spec.solid_front && face == 0);
        if hides(*height, shown) {
            return Some(());
        }
        *height = shown;
        let px = res.get_mut(i * n..(i + 1) * n)?;
        self.write_face(block, face, (fx, fy), px)
    }

    /// Write `face` of `block` into pixel `px` centred at `(fx, fy)`: the front
    /// face shows the shifted source, every face can instead be flat-shaded.
    fn write_face(&self, block: &Block, face: u8, (fx, fy): (f32, f32), px: &mut [f32]) -> Option<()> {
        let n = self.src.ch;
        if face == 0 && !self.spec.solid_front {
            let (sx, sy) = ((fx - (block.m.0 - self.centre.0) * block.off).floor() as i32, (fy - (block.m.1 - self.centre.1) * block.off).floor() as i32);
            read_px(self.src, sx.clamp(block.r.x0, block.r.x1 - 1), sy.clamp(block.r.y0, block.r.y1 - 1), px);
        } else {
            let shade = face_shade(face);
            let sub = subtractive(self.ctx);
            for (v, c) in px.iter_mut().zip(&block.col).take(ncol(self.ctx, n)) {
                *v = if sub { 1.0 - (1.0 - *c) * shade } else { *c * shade }.clamp(0.0, 1.0);
            }
            if self.ctx.alpha {
                *px.last_mut()? = block.col.get(n - 1).copied()?;
            }
        }
        Some(())
    }
}

/// Which face of the swept block a pixel shows: 0 front, 1/2 right/left, 3/4 bottom/top.
fn block_face(hi: f32, x_exits_first: bool, ox: f32, oy: f32) -> u8 {
    if hi >= 1.0 {
        0
    } else if x_exits_first {
        if ox > 0.0 { 1 } else { 2 }
    } else if oy > 0.0 {
        3
    } else {
        4
    }
}

/// The share of the cell's average colour that a face shows. The light comes from the top left, and
/// only the top side is lighter than the front.
pub(super) fn face_shade(face: u8) -> f32 {
    match face {
        0 => 1.0,
        1 => 0.9375, // left side (block shifted right)
        2 => 0.875,  // right side
        3 => 1.125,  // top side
        _ => 0.8125, // bottom side
    }
}

/// How much farther the front face of a block reaches to each side than its base. A solid front face is the whole cell scaled
/// from the image centre by the factor `1 + off` that moves it away from there (#29795, measured).
pub(super) fn growth(spec: &ExtrudeSpec, half: f32, off: f32) -> f32 {
    if spec.solid_front { half * off } else { 0.0 }
}

/// The left and right, and the top and bottom edge of the solid front face over the cell around `m`. Each is worked out from the
/// grid line it starts at alone, so that two blocks of one height share the edge between them to the last bit.
pub(super) fn front_edges(spec: &ExtrudeSpec, m: (f32, f32), half: f32, centre: (f32, f32), off: f32) -> Option<[(f32, f32); 2]> {
    let scaled = |edge: f32, centre: f32| edge + (edge - centre) * off;
    let edges = |m: f32, centre: f32| (scaled(m - half, centre), scaled(m + half, centre));
    spec.solid_front.then(|| [edges(m.0, centre.0), edges(m.1, centre.1)])
}

/// How many cells away a block can still reach a pixel.
pub(super) fn search_range(spec: &ExtrudeSpec, reach: f32, half_diag: f32, cs: f32) -> i32 {
    ((reach + growth(spec, cs / 2.0, reach / half_diag)) / cs).ceil() as i32 + 1
}

/// Whether what a pixel shows, the height of its block and whether it is a solid front face, hides another block there. The
/// higher block wins, and of two equally high ones the first; but a solid front face covers a side of the same height, so that
/// equally high blocks meet without gaps.
pub(super) fn hides(shown: (f32, bool), other: (f32, bool)) -> bool {
    shown.0 >= other.0 && !(shown.0 == other.0 && other.1 && !shown.1)
}

/// The part of the way from the base (0) to the front face (1) on which the block's square holds `p`, along one axis. The
/// square starts `half` to each side of `m` and moves by `o`, or its edges move to those of a solid `front`.
pub(super) fn interval(p: f32, m: f32, o: f32, half: f32, front: Option<(f32, f32)>) -> Option<(f32, f32)> {
    if let Some((left, right)) = front {
        let (mut lo, mut hi) = (0.0f32, 1.0f32);
        // Right of the left edge and left of the right one: `rate * t <= room` for each.
        for (rate, room) in [(left - (m - half), p - (m - half)), ((m + half) - right, (m + half) - p)] {
            if rate.abs() < 1e-6 {
                if room < 0.0 {
                    return None;
                }
            } else if rate > 0.0 {
                hi = hi.min(room / rate);
            } else {
                lo = lo.max(room / rate);
            }
        }
        // The front's own edges decide what it covers: rounding along the way opens no seam beside it.
        if (left..=right).contains(&p) {
            return Some((lo.min(1.0), 1.0));
        }
        return (lo <= hi).then_some((lo, hi));
    }
    if o.abs() < 1e-6 {
        return ((p - m).abs() <= half).then_some((0.0, 1.0));
    }
    let (a, b) = ((p - m - half) / o, (p - m + half) / o);
    let (lo, hi) = (a.min(b).max(0.0), a.max(b).min(1.0));
    (lo <= hi).then_some((lo, hi))
}
