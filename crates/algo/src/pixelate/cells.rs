//! Reuse the jittered lattice in cell space. Raster work stays in the original
//! row/candidate order, including f32 ties.
use super::{Ctx, Image, MAXC, Rect, cell_point, crystallize_spacing, dot_blend_weight, hash01, lay_dot, native, ncol, subtractive};

#[derive(Clone, Copy)]
struct Site {
    point: (f32, f32),
    color: [f32; MAXC],
    radius: f32,
    sampled: bool,
}

struct Grid {
    x0: i32,
    y0: i32,
    width: usize,
    sites: Vec<Site>,
}

/// The pixel of `bounds` nearest to `(x, y)`: Crystallize samples there for a point off the image.
pub(super) fn onto(bounds: Rect, x: i32, y: i32) -> (i32, i32) {
    (x.clamp(bounds.x0, bounds.x1.saturating_sub(1).max(bounds.x0)), y.clamp(bounds.y0, bounds.y1.saturating_sub(1).max(bounds.y0)))
}

fn key(p: i32, origin: f32, cell: f32) -> i32 {
    ((p as f32 + 0.5 - origin) / cell).floor() as i32
}

impl Grid {
    fn new(src: &Image, area: Rect, ctx: &Ctx, cell: f32, seed: u32, dots: bool) -> Option<Self> {
        if src.data.len() != (src.rect.width() as usize).checked_mul(src.rect.height() as usize)?.checked_mul(src.ch)? {
            return None;
        }
        Self::new_with(area, ctx, src.ch, cell, seed, dots, |sx, sy, color| {
            let (sx, sy) = if dots { (sx, sy) } else { onto(ctx.bounds, sx, sy) };
            for (c, value) in color.iter_mut().enumerate() {
                *value = src.get(sx, sy, c);
            }
            src.rect.contains(sx, sy) && ctx.bounds.contains(sx, sy)
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn new_with(area: Rect, ctx: &Ctx, n: usize, cell: f32, seed: u32, dots: bool, sample: impl Fn(i32, i32, &mut [f32]) -> bool) -> Option<Self> {
        if area.is_empty() || !cell.is_finite() || cell < 2.0 || n == 0 || n > MAXC {
            return None;
        }
        let origin = (ctx.bounds.x0 as f32, ctx.bounds.y0 as f32);
        let x0 = key(area.x0, origin.0, cell).checked_sub(1)?;
        let y0 = key(area.y0, origin.1, cell).checked_sub(1)?;
        let x1 = key(area.x1.checked_sub(1)?, origin.0, cell).checked_add(1)?;
        let y1 = key(area.y1.checked_sub(1)?, origin.1, cell).checked_add(1)?;
        let width = usize::try_from(x1.checked_sub(x0)?.checked_add(1)?).ok()?;
        let height = usize::try_from(y1.checked_sub(y0)?.checked_add(1)?).ok()?;
        let len = width.checked_mul(height)?;
        // Optional tile-local scratch, at most 16 MiB even for a direct kernel call.
        if len.checked_mul(std::mem::size_of::<Site>())? > 16 * 1024 * 1024 {
            return None;
        }
        let mut sites = Vec::new();
        sites.try_reserve_exact(len).ok()?;
        let cc = ncol(ctx, n);
        let sub = subtractive(ctx);
        for gy in y0..=y1 {
            for gx in x0..=x1 {
                let point = cell_point(gx, gy, cell, seed, origin);
                let (sx, sy) = (point.0.floor() as i32, point.1.floor() as i32);
                let mut color = [0.0; MAXC];
                let sampled = sample(sx, sy, color.get_mut(..n)?);
                let radius = if dots {
                    let j = (hash01(gx, gy, 17, seed) - 0.5) * 0.08;
                    for value in color.iter_mut().take(cc) {
                        *value = (*value + if sub { -j } else { j }).clamp(0.0, 1.0);
                    }
                    cell * (0.45 + 0.35 * hash01(gx, gy, 13, seed))
                } else {
                    0.0
                };
                sites.push(Site { point, color, radius, sampled });
            }
        }
        Some(Self { x0, y0, width, sites })
    }

    fn neighbours(&self, cx: i32, cy: i32) -> Option<[usize; 9]> {
        let x = usize::try_from(cx.checked_sub(1)?.checked_sub(self.x0)?).ok()?;
        let y = usize::try_from(cy.checked_sub(1)?.checked_sub(self.y0)?).ok()?;
        if x.checked_add(2)? >= self.width {
            return None;
        }
        let start = y.checked_mul(self.width)?.checked_add(x)?;
        let last = start.checked_add(2 * self.width)?.checked_add(2)?;
        self.sites.get(last)?;
        Some(std::array::from_fn(|i| start + i / 3 * self.width + i % 3))
    }
}

/// Contiguous x runs with the same base cell. Evaluate the old f32 mapping once
/// per column, rather than use an inverse mapping that could round differently.
fn runs(area: Rect, origin: f32, cell: f32) -> Vec<(i32, i32, i32)> {
    let mut runs: Vec<(i32, i32, i32)> = Vec::new();
    for x in area.x0..area.x1 {
        let cx = key(x, origin, cell);
        if let Some(last) = runs.last_mut()
            && last.0 == cx
        {
            last.2 = x + 1;
        } else {
            runs.push((cx, x, x + 1));
        }
    }
    runs
}

/// Bounds on the *same f32 score* used by the scalar comparison. Along a
/// scanline, squared x distance has its maximum at an endpoint and its lower
/// bound at the clamped site centre. IEEE subtraction, square, addition and
/// sqrt are monotone on these nonnegative inputs, so these bounds also cover
/// rounding. No estimated bisectors or epsilon decide ownership.
fn score_range<const DOTS: bool>(site: &Site, x0: i32, x1: i32, y: i32) -> (f32, f32) {
    let left = x0 as f32 + 0.5;
    let right = (x1 - 1) as f32 + 0.5;
    let dy2 = (site.point.1 - (y as f32 + 0.5)).powi(2);
    let near = (site.point.0 - site.point.0.clamp(left, right)).powi(2) + dy2;
    let far = (site.point.0 - left).powi(2).max((site.point.0 - right).powi(2)) + dy2;
    if DOTS { (site.radius - far.sqrt(), site.radius - near.sqrt()) } else { (-far, -near) }
}

fn score<const DOTS: bool>(site: &Site, x: i32, y: i32) -> f32 {
    let d = (site.point.0 - (x as f32 + 0.5)).powi(2) + (site.point.1 - (y as f32 + 0.5)).powi(2);
    if DOTS { site.radius - d.sqrt() } else { -d }
}

/// Certify a whole Pointillize run when one dot is fully opaque (`lower >= 0.5`) and at least
/// 1 px deeper than every other candidate (`lower - 1.0 >= other.1`), or when no dot reaches the
/// run. Border pixels fall down to scalar evaluation keeping both `best` and runner-up `second`.
#[allow(clippy::too_many_arguments)]
fn certified_dot_span(
    grid: &Grid,
    ids: &[usize; 9],
    x0: i32,
    y: i32,
    owners: &mut [u32],
    depths: &mut [f32],
    second_owners: &mut [u32],
    second_depths: &mut [f32],
) -> Option<()> {
    let len = owners.len();
    if len == 0 {
        return Some(());
    }
    if len == 1 {
        let mut top = (-0.5f32, None);
        let mut runner = (-0.5f32, None);
        for &i in ids {
            let value = score::<true>(grid.sites.get(i)?, x0, y);
            if value > -0.5 {
                if value > top.0 {
                    runner = top;
                    top = (value, Some(i));
                } else if value > runner.0 {
                    runner = (value, Some(i));
                }
            }
        }
        owners[0] = top.1.map_or(u32::MAX, |i| i as u32);
        depths[0] = top.0;
        second_owners[0] = runner.1.map_or(u32::MAX, |i| i as u32);
        second_depths[0] = runner.0;
        return Some(());
    }
    let x1 = x0.checked_add(i32::try_from(len).ok()?)?;
    let middle = x0 + (len / 2) as i32;
    let mut best = (-0.5f32, None);
    for &i in ids {
        let value = score::<true>(grid.sites.get(i)?, middle, y);
        if value > best.0 {
            best = (value, Some(i));
        }
    }
    if let Some(i) = best.1 {
        let site = grid.sites.get(i)?;
        let lower = score_range::<true>(site, x0, x1, y).0;
        let certified = lower >= 0.5
            && ids.iter().filter(|&&j| j != i).all(|&j| grid.sites.get(j).is_some_and(|other| lower - 1.0 >= score_range::<true>(other, x0, x1, y).1));
        if certified {
            owners.fill(i as u32);
            depths.fill(0.5);
            second_owners.fill(u32::MAX);
            second_depths.fill(-0.5);
            return Some(());
        }
    } else if ids.iter().all(|&i| grid.sites.get(i).is_some_and(|site| score_range::<true>(site, x0, x1, y).1 <= -0.5)) {
        owners.fill(u32::MAX);
        depths.fill(-0.5);
        second_owners.fill(u32::MAX);
        second_depths.fill(-0.5);
        return Some(());
    }
    let half = len / 2;
    let (left, right) = owners.split_at_mut(half);
    let (ld, rd) = depths.split_at_mut(half);
    let (sl, sr) = second_owners.split_at_mut(half);
    let (sld, srd) = second_depths.split_at_mut(half);
    certified_dot_span(grid, ids, x0, y, left, ld, sl, sld)?;
    certified_dot_span(grid, ids, x0 + half as i32, y, right, rd, sr, srd)
}

/// Certify a whole run when one candidate's worst score beats every other's
/// best. Ambiguous runs split down to scalar pixels. Depth is bounded by the
/// output tile width (at most 11 splits for a 2048-pixel application tile).
fn certified_span<const DOTS: bool>(grid: &Grid, ids: &[usize; 9], x0: i32, y: i32, owners: &mut [u32], depths: &mut [f32]) -> Option<()> {
    let len = owners.len();
    if len == 0 {
        return Some(());
    }
    let x1 = x0.checked_add(i32::try_from(len).ok()?)?;
    let middle = x0 + (len / 2) as i32;
    let mut best = (if DOTS { -0.5 } else { -f32::MAX }, None);
    for &i in ids {
        let value = score::<DOTS>(grid.sites.get(i)?, middle, y);
        if value > best.0 {
            best = (value, Some(i));
        }
    }
    if let Some(i) = best.1 {
        let site = grid.sites.get(i)?;
        let lower = score_range::<DOTS>(site, x0, x1, y).0;
        let certified = (!DOTS || lower > -0.5)
            && ids.iter().filter(|&&j| j != i).all(|&j| grid.sites.get(j).is_some_and(|other| lower > score_range::<DOTS>(other, x0, x1, y).1));
        if len == 1 || certified {
            owners.fill(i as u32);
            if DOTS {
                if lower >= 0.5 {
                    depths.fill(0.5);
                } else {
                    for (offset, depth) in depths.iter_mut().enumerate() {
                        *depth = score::<true>(site, x0 + offset as i32, y);
                    }
                }
            }
            return Some(());
        }
    } else if len == 1 || ids.iter().all(|&i| grid.sites.get(i).is_some_and(|site| score_range::<DOTS>(site, x0, x1, y).1 <= -0.5)) {
        owners.fill(u32::MAX);
        return Some(());
    }
    let half = len / 2;
    let (left, right) = owners.split_at_mut(half);
    let (ld, rd) = depths.split_at_mut(half);
    certified_span::<DOTS>(grid, ids, x0, y, left, ld)?;
    certified_span::<DOTS>(grid, ids, x0 + half as i32, y, right, rd)
}

/// Perpendicular distance from a pixel (with squared distances `d1 <= d2` to `p1` and `p2`)
/// to the perpendicular bisector between `p1` and `p2`. Returns `f32::INFINITY` when the
/// sites coincide or coordinates overflow so no blend happens.
pub(super) fn bisector_distance(p1: (f32, f32), p2: (f32, f32), d1: f32, d2: f32) -> f32 {
    bisector_distance_with_span(site_span(p1, p2), d1, d2)
}

fn site_span(p1: (f32, f32), p2: (f32, f32)) -> f32 {
    ((p2.0 - p1.0).powi(2) + (p2.1 - p1.1).powi(2)).sqrt()
}

fn bisector_distance_with_span(span: f32, d1: f32, d2: f32) -> f32 {
    if span > 0.0 && span.is_finite() { (d2 - d1) / (2.0 * span) } else { f32::INFINITY }
}

/// Blend a pixel near a Voronoi border between its owning cell `c1` and neighbouring cell `c2`,
/// where `weight` is `c2`'s share in `(0.0, 0.5]`. Flat regions (`c1 == c2` bitwise) copy `c1`
/// verbatim so rounding never alters flat colours. With alpha, mixing is premultiplied so
/// zero-alpha cells never bleed their colour into visible neighbours (#27663). When the blended
/// alpha is nonpositive or NaN, keep the owning cell's colour.
pub(super) fn mix_cells(dst: &mut [f32], c1: &[f32], c2: &[f32], weight: f32, alpha: bool) {
    let n = dst.len();
    if c1.len() < n || c2.len() < n {
        return;
    }
    if c1[..n].iter().zip(&c2[..n]).all(|(a, b)| a.to_bits() == b.to_bits()) {
        dst.copy_from_slice(&c1[..n]);
        return;
    }
    let w1 = 1.0 - weight;
    let w2 = weight;
    if alpha && n > 1 {
        let a1 = c1[n - 1];
        let a2 = c2[n - 1];
        let wa1 = a1 * w1;
        let wa2 = a2 * w2;
        let a = wa1 + wa2;
        dst[n - 1] = a;
        if a > 0.0 {
            if wa2 == 0.0 {
                dst[..n - 1].copy_from_slice(&c1[..n - 1]);
            } else if wa1 == 0.0 {
                dst[..n - 1].copy_from_slice(&c2[..n - 1]);
            } else {
                for ((d, &s1), &s2) in dst[..n - 1].iter_mut().zip(&c1[..n - 1]).zip(&c2[..n - 1]) {
                    *d = (s1 * wa1 + s2 * wa2) / a;
                }
            }
        } else {
            dst[..n - 1].copy_from_slice(&c1[..n - 1]);
        }
    } else {
        for ((d, &s1), &s2) in dst.iter_mut().zip(&c1[..n]).zip(&c2[..n]) {
            *d = s1 * w1 + s2 * w2;
        }
    }
}

/// Certify a whole run for Crystallize when one candidate strictly owns every pixel
/// in `[x0, x1)` and lies at least half a pixel from every other candidate's bisector.
/// Runs near a border split down to single pixels, where the exact scalar nearest-site
/// and bisector-distance checks run.
fn crystallize_span(grid: &Grid, ids: &[usize; 9], x0: i32, y: i32, owners: &mut [u32], others: &mut [u32], weights: &mut [f32]) -> Option<()> {
    let len = owners.len();
    if len == 0 {
        return Some(());
    }
    let x1 = x0.checked_add(i32::try_from(len).ok()?)?;
    if len == 1 {
        let fx = x0 as f32 + 0.5;
        let fy = y as f32 + 0.5;
        let mut dists = [f32::MAX; 9];
        let mut best_d = f32::MAX;
        let mut best_k = 4usize;
        for (k, &id) in ids.iter().enumerate() {
            let site = grid.sites.get(id)?;
            let d = (site.point.0 - fx).powi(2) + (site.point.1 - fy).powi(2);
            dists[k] = d;
            if d < best_d {
                best_d = d;
                best_k = k;
            }
        }
        let owner_id = *ids.get(best_k)?;
        let p1 = grid.sites.get(owner_id)?.point;
        let d1 = dists[best_k];
        let mut best_h = 0.5f32;
        let mut other_id = u32::MAX;
        for (k, &id) in ids.iter().enumerate() {
            if k == best_k {
                continue;
            }
            let p2 = grid.sites.get(id)?.point;
            let h = bisector_distance(p1, p2, d1, dists[k]);
            if h < best_h {
                best_h = h;
                other_id = id as u32;
            }
        }
        *owners.first_mut()? = owner_id as u32;
        *others.first_mut()? = other_id;
        *weights.first_mut()? = if other_id != u32::MAX { (0.5 - best_h).clamp(0.0, 0.5) } else { 0.0 };
        return Some(());
    }
    let middle = x0 + (len / 2) as i32;
    let mut best = (-f32::MAX, None);
    for &i in ids {
        let value = score::<false>(grid.sites.get(i)?, middle, y);
        if value > best.0 {
            best = (value, Some(i));
        }
    }
    if let Some(i) = best.1 {
        let site = grid.sites.get(i)?;
        let far_i = -score_range::<false>(site, x0, x1, y).0;
        let certified = ids.iter().filter(|&&j| j != i).all(|&j| {
            grid.sites.get(j).is_some_and(|other| {
                let near_j = -score_range::<false>(other, x0, x1, y).1;
                near_j > far_i && bisector_distance(site.point, other.point, far_i, near_j) >= 0.5
            })
        });
        if certified {
            owners.fill(i as u32);
            others.fill(u32::MAX);
            weights.fill(0.0);
            return Some(());
        }
    }
    let half = len / 2;
    let (lo, ro) = owners.split_at_mut(half);
    let (ln, rn) = others.split_at_mut(half);
    let (lw, rw) = weights.split_at_mut(half);
    crystallize_span(grid, ids, x0, y, lo, ln, lw)?;
    crystallize_span(grid, ids, x0 + half as i32, y, ro, rn, rw)
}

pub(super) fn crystallize(src: &Image, out: Rect, ctx: &Ctx, cell_size: f32, seed: u32) -> Option<Vec<f32>> {
    let cell = crystallize_spacing(cell_size);
    let grid = Grid::new(src, out, ctx, cell, seed, false)?;
    crystallize_grid(src, out, ctx, cell, &grid)
}

/// Per-row scratch buffers for Crystallize owner and border-blend resolution.
struct CrystallizeRow {
    distances: Vec<f32>,
    best_hs: Vec<f32>,
    owners: Vec<u32>,
    others: Vec<u32>,
    weights: Vec<f32>,
}

impl CrystallizeRow {
    fn new(width: usize) -> Self {
        Self {
            distances: vec![f32::MAX; width],
            best_hs: vec![0.5f32; width],
            owners: vec![0u32; width],
            others: vec![u32::MAX; width],
            weights: vec![0.0f32; width],
        }
    }

    fn reset(&mut self) {
        self.distances.fill(f32::MAX);
        self.best_hs.fill(0.5);
        self.others.fill(u32::MAX);
        self.weights.fill(0.0);
    }

    /// Resolve owners and border-blend weights for one run, reusing site-pair spans across its pixels.
    fn scan_run(&mut self, grid: &Grid, neighbours: &[usize; 9], x0: i32, fy: f32, range: std::ops::Range<usize>) -> Option<()> {
        let distances = self.distances.get_mut(range.clone())?;
        let best_hs = self.best_hs.get_mut(range.clone())?;
        let owners = self.owners.get_mut(range.clone())?;
        let others = self.others.get_mut(range.clone())?;
        let weights = self.weights.get_mut(range)?;
        let mut points = [(0.0, 0.0); 9];
        for (point, &id) in points.iter_mut().zip(neighbours) {
            *point = grid.sites.get(id)?.point;
        }
        let dy2s = points.map(|(_, y)| (y - fy).powi(2));
        owners.fill(4);
        for (k, (&(px, _), dy2)) in points.iter().zip(dy2s).enumerate() {
            for (offset, (distance, owner)) in distances.iter_mut().zip(owners.iter_mut()).enumerate() {
                let fx = (x0 + offset as i32) as f32 + 0.5;
                let d = (px - fx).powi(2) + dy2;
                if d < *distance {
                    *distance = d;
                    *owner = k as u32;
                }
            }
        }
        let mut used = [false; 9];
        for &owner in owners.iter() {
            used[owner as usize] = true;
        }
        let mut spans = [[0.0; 9]; 9];
        for (k, &point) in points.iter().enumerate() {
            for (j, &other) in points.iter().enumerate().skip(k + 1) {
                if used[k] || used[j] {
                    let span = site_span(point, other);
                    spans[k][j] = span;
                    spans[j][k] = span;
                }
            }
        }
        for (((&(px, _), dy2), &id), site_spans) in points.iter().zip(dy2s).zip(neighbours).zip(&spans) {
            for (offset, (((&d1, &owner), best_h), other_slot)) in
                distances.iter().zip(owners.iter()).zip(best_hs.iter_mut()).zip(others.iter_mut()).enumerate()
            {
                let fx = (x0 + offset as i32) as f32 + 0.5;
                let d2 = (px - fx).powi(2) + dy2;
                let span = site_spans[owner as usize];
                // A squared-distance gap of at least one site span is at least half a pixel from its bisector.
                if d2 - d1 < span {
                    let h = bisector_distance_with_span(span, d1, d2);
                    if h < *best_h {
                        *best_h = h;
                        *other_slot = id as u32;
                    }
                }
            }
        }
        for (owner, (weight, (&best_h, &other_slot))) in owners.iter_mut().zip(weights.iter_mut().zip(best_hs.iter().zip(others.iter()))) {
            *owner = neighbours[*owner as usize] as u32;
            if other_slot != u32::MAX {
                *weight = (0.5 - best_h).clamp(0.0, 0.5);
            }
        }
        Some(())
    }
}

fn crystallize_grid(src: &Image, out: Rect, ctx: &Ctx, cell: f32, grid: &Grid) -> Option<Vec<f32>> {
    let n = src.ch;
    let b = ctx.bounds;
    let origin = (b.x0 as f32, b.y0 as f32);
    let mut result = if src.rect == out { src.data.clone() } else { src.crop(out) };
    let width = out.width() as usize;
    let stride = width.checked_mul(n)?;
    let columns = runs(out, origin.0, cell);
    let mut scratch = CrystallizeRow::new(width);
    for (row, pixels) in result.chunks_exact_mut(stride).enumerate() {
        let y = out.y0.checked_add(i32::try_from(row).ok()?)?;
        let fy = y as f32 + 0.5;
        let cy = key(y, origin.1, cell);
        scratch.reset();
        for &(cx, x0, x1) in &columns {
            let neighbours = grid.neighbours(cx, cy)?;
            let start = usize::try_from(x0.checked_sub(out.x0)?).ok()?;
            let end = usize::try_from(x1.checked_sub(out.x0)?).ok()?;
            if cell >= 32.0 && out.width() <= 2048 {
                crystallize_span(
                    grid,
                    &neighbours,
                    x0,
                    y,
                    scratch.owners.get_mut(start..end)?,
                    scratch.others.get_mut(start..end)?,
                    scratch.weights.get_mut(start..end)?,
                )?;
            } else {
                scratch.scan_run(grid, &neighbours, x0, fy, start..end)?;
            }
        }
        for (x, ((pixel, &owner), (&other, &weight))) in
            pixels.chunks_exact_mut(n).zip(&scratch.owners).zip(scratch.others.iter().zip(&scratch.weights)).enumerate()
        {
            if !b.contains(out.x0 + x as i32, y) {
                continue;
            }
            let site = grid.sites.get(owner as usize)?;
            if !site.sampled {
                continue;
            }
            if weight > 0.0
                && let Some(neighbour) = grid.sites.get(other as usize)
                && neighbour.sampled
            {
                mix_cells(pixel, site.color.get(..n)?, neighbour.color.get(..n)?, weight, ctx.alpha);
            } else {
                pixel.copy_from_slice(site.color.get(..n)?);
            }
        }
    }
    Some(result)
}

/// A site may only compete in its own base column and its two neighbours.
/// Derive the inclusive pixel runs from the exact forward f32 cell mapping.
fn influence_columns(out: Rect, origin: f32, cell: f32, grid: &Grid) -> Option<Vec<(i32, i32)>> {
    let columns = runs(out, origin, cell);
    (0..grid.width)
        .map(|column| {
            let gx = grid.x0.checked_add(i32::try_from(column).ok()?)?;
            let lo = columns.partition_point(|&(cx, _, _)| cx < gx - 1);
            let hi = columns.partition_point(|&(cx, _, _)| cx <= gx + 1);
            if lo == hi {
                return Some((out.x0, out.x0));
            }
            Some((columns.get(lo)?.1, columns.get(hi - 1)?.2))
        })
        .collect()
}

pub(super) fn pointillize(src: &Image, out: Rect, ctx: &Ctx, cell_size: f32, seed: u32, background: [f32; 4]) -> Option<Vec<f32>> {
    let cell = cell_size.max(2.0);
    // This path uses integer pixel centres and conservative one-pixel support
    // margins. Beyond exact half-integer f32 coordinates use the scalar kernel.
    if cell > 4096.0 || [out.x0, out.y0, out.x1, out.y1].iter().any(|v| v.unsigned_abs() > 4_000_000) {
        return None;
    }
    let grid = Grid::new(src, out, ctx, cell, seed, true)?;
    pointillize_grid(src, out, ctx, cell, background, &grid)
}

fn pointillize_grid(src: &Image, out: Rect, ctx: &Ctx, cell: f32, background: [f32; 4], grid: &Grid) -> Option<Vec<f32>> {
    let origin = (ctx.bounds.x0 as f32, ctx.bounds.y0 as f32);
    let bg = native(ctx, background);
    let n = src.ch;
    let mut result = if src.rect == out { src.data.clone() } else { src.crop(out) };
    let columns = influence_columns(out, origin.0, cell, grid)?;
    let base_runs = runs(out, origin.0, cell);
    let width = out.width() as usize;
    let stride = width.checked_mul(n)?;
    let mut depths = vec![-0.5f32; width];
    let mut owners = vec![u32::MAX; width];
    let mut second_depths = vec![-0.5f32; width];
    let mut second_owners = vec![u32::MAX; width];
    for (row, pixels) in result.chunks_exact_mut(stride).enumerate() {
        let y = out.y0.checked_add(i32::try_from(row).ok()?)?;
        let cy = key(y, origin.1, cell);
        depths.fill(-0.5);
        owners.fill(u32::MAX);
        second_depths.fill(-0.5);
        second_owners.fill(u32::MAX);
        if cell >= 32.0 && out.width() <= 2048 {
            certified_row(grid, &base_runs, out, cy, y, &mut owners, &mut depths, &mut second_owners, &mut second_depths)?;
        } else {
            scan_row(grid, &columns, out, cy, y, &mut owners, &mut depths, &mut second_owners, &mut second_depths)?;
        }
        composite_row(pixels, &depths, &owners, &second_depths, &second_owners, grid, ctx, bg)?;
    }
    Some(result)
}

/// Resolve one output row's dot owners through the certified run spans.
#[allow(clippy::too_many_arguments)]
fn certified_row(
    grid: &Grid,
    base_runs: &[(i32, i32, i32)],
    out: Rect,
    cy: i32,
    y: i32,
    owners: &mut [u32],
    depths: &mut [f32],
    second_owners: &mut [u32],
    second_depths: &mut [f32],
) -> Option<()> {
    for &(cx, x0, x1) in base_runs {
        let ids = grid.neighbours(cx, cy)?;
        let start = usize::try_from(x0.checked_sub(out.x0)?).ok()?;
        let end = usize::try_from(x1.checked_sub(out.x0)?).ok()?;
        certified_dot_span(
            grid,
            &ids,
            x0,
            y,
            owners.get_mut(start..end)?,
            depths.get_mut(start..end)?,
            second_owners.get_mut(start..end)?,
            second_depths.get_mut(start..end)?,
        )?;
    }
    Some(())
}

/// Resolve one output row's dot owners by scanning the 3x3 neighbouring cells.
#[allow(clippy::too_many_arguments)]
fn scan_row(
    grid: &Grid,
    columns: &[(i32, i32)],
    out: Rect,
    cy: i32,
    y: i32,
    owners: &mut [u32],
    depths: &mut [f32],
    second_owners: &mut [u32],
    second_depths: &mut [f32],
) -> Option<()> {
    let fy = y as f32 + 0.5;
    for gy in cy.checked_sub(1)?..=cy.checked_add(1)? {
        let row = usize::try_from(gy.checked_sub(grid.y0)?).ok()?.checked_mul(grid.width)?;
        // Global gy/gx order is the original dy/dx tie order at every pixel.
        for (column, &span) in columns.iter().enumerate() {
            if span.0 >= span.1 {
                continue;
            }
            let i = row.checked_add(column)?;
            scan_site(grid, i, fy, span, out, owners, depths, second_owners, second_depths)?;
        }
    }
    Some(())
}

/// Let one site claim the pixels of the current row it reaches within `[x0, x1)`.
#[allow(clippy::too_many_arguments)]
fn scan_site(
    grid: &Grid,
    i: usize,
    fy: f32,
    (x0, x1): (i32, i32),
    out: Rect,
    owners: &mut [u32],
    depths: &mut [f32],
    second_owners: &mut [u32],
    second_depths: &mut [f32],
) -> Option<()> {
    let site = grid.sites.get(i)?;
    let dy2 = (site.point.1 - fy).powi(2);
    let reach = f64::from(site.radius) + 1.5;
    let square = reach * reach - f64::from(dy2);
    if square < 0.0 {
        return Some(());
    }
    // The extra pixel covers subtraction/square/sqrt rounding for
    // the bounded coordinates/radii above. The exact old depth
    // comparison still decides every candidate that survives.
    let reach_x = square.max(0.0).sqrt() + 1.0;
    let lo = ((f64::from(site.point.0) - 0.5 - reach_x).floor() as i32).max(x0);
    let hi = ((f64::from(site.point.0) - 0.5 + reach_x).ceil() as i32).min(x1);
    if lo >= hi {
        return Some(());
    }
    let start = usize::try_from(lo.checked_sub(out.x0)?).ok()?;
    let end = usize::try_from(hi.checked_sub(out.x0)?).ok()?;
    for (offset, (((depth, owner), second_depth), second_owner)) in depths
        .get_mut(start..end)?
        .iter_mut()
        .zip(owners.get_mut(start..end)?)
        .zip(second_depths.get_mut(start..end)?)
        .zip(second_owners.get_mut(start..end)?)
        .enumerate()
    {
        let fx = (lo + offset as i32) as f32 + 0.5;
        let d = ((site.point.0 - fx).powi(2) + dy2).sqrt();
        let candidate = site.radius - d;
        if candidate > *depth {
            *second_depth = *depth;
            *second_owner = *owner;
            *depth = candidate;
            *owner = i as u32;
        } else if candidate > *second_depth {
            *second_depth = candidate;
            *second_owner = i as u32;
        }
    }
    Some(())
}

/// Blend each pixel of a row with the background, runner-up dot at touching borders, and owning dot.
#[allow(clippy::too_many_arguments)]
fn composite_row(
    pixels: &mut [f32],
    depths: &[f32],
    owners: &[u32],
    second_depths: &[f32],
    second_owners: &[u32],
    grid: &Grid,
    ctx: &Ctx,
    bg: [f32; 8],
) -> Option<()> {
    let n = pixels.len() / depths.len().max(1);
    for ((((pixel, &depth), &owner), &second_depth), &second_owner) in pixels.chunks_exact_mut(n).zip(depths).zip(owners).zip(second_depths).zip(second_owners)
    {
        let a_orig = if ctx.alpha { *pixel.get(n - 1)? } else { 1.0 };
        let mut canvas = bg;
        if ctx.alpha {
            *canvas.get_mut(n - 1)? = a_orig.max(bg.get(n - 1)?.min(1.0));
        }
        if owner != u32::MAX {
            let dot = grid.sites.get(owner as usize)?;
            let mut color = dot.color;
            let mut runner = None;
            if second_owner != u32::MAX
                && let Some(w) = dot_blend_weight(depth, second_depth)
            {
                runner = Some((grid.sites.get(second_owner as usize)?.color.get(..n)?, w));
            }
            lay_dot(canvas.get_mut(..n)?, color.get_mut(..n)?, depth, runner, ctx.alpha);
        }
        pixel.copy_from_slice(canvas.get(..n)?);
    }
    Some(())
}

/// The filters sample cell centres, not a dense neighbourhood. On ordinary
/// tiles read those sparse samples directly; keep only the original output
/// pixels for alpha and selection mixing.
#[allow(clippy::too_many_arguments)]
pub(crate) fn tile(
    surface: &photocraft_raster::Surface,
    out: Rect,
    ctx: &Ctx,
    cell: f32,
    seed: u32,
    background: Option<[f32; 4]>,
    extent: Option<Rect>,
) -> Option<(Image, Vec<f32>)> {
    if !cell.is_finite()
        || !(2.0..=300.0).contains(&cell)
        || out.is_empty()
        || out.width() > 2048
        || out.height() > 2048
        || [out.x0, out.y0, out.x1, out.y1].iter().any(|v| v.unsigned_abs() > 4_000_000)
        || extent.is_some_and(|e| e.is_empty() || out.intersect(&e) != out)
    {
        return None;
    }
    let dots = background.is_some();
    // Crystallize (no background) packs its points tighter than the Cell Size.
    let cell = if dots { cell } else { crystallize_spacing(cell) };
    let grid = Grid::new_with(out, ctx, surface.channels(), cell, seed, dots, |sx, sy, color| {
        let (px, py) = if dots { (sx, sy) } else { onto(ctx.bounds, sx, sy) };
        let (x, y) = match extent {
            Some(e) => (px.clamp(e.x0, e.x1 - 1), py.clamp(e.y0, e.y1 - 1)),
            None => (px, py),
        };
        surface.read_pixel(x, y, color);
        ctx.bounds.contains(px, py)
    })?;
    let original = Image::read(surface, out);
    let data = match background {
        Some(bg) => pointillize_grid(&original, out, ctx, cell, bg, &grid)?,
        None => crystallize_grid(&original, out, ctx, cell, &grid)?,
    };
    Some((original, data))
}

/// Same rounding and native byte order as Surface::write_region, before the
/// worker hands its result back. Bounds the allocation and retains float data
/// if an optional encode buffer cannot be reserved.
pub(crate) fn encode(format: photocraft_color::PixelFormat, samples: &[f32]) -> Option<Vec<u8>> {
    use photocraft_color::SampleType;
    let mut bytes = Vec::new();
    let len = samples.len().checked_mul(format.sample.bytes())?;
    bytes.try_reserve_exact(len).ok()?;
    bytes.resize(len, 0);
    match format.sample {
        SampleType::U8 => {
            for (dst, value) in bytes.iter_mut().zip(samples) {
                *dst = (value.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            }
        }
        SampleType::U16 => {
            for (dst, value) in bytes.as_chunks_mut::<2>().0.iter_mut().zip(samples) {
                dst.copy_from_slice(&((value.clamp(0.0, 1.0) * 65535.0 + 0.5) as u16).to_ne_bytes());
            }
        }
        SampleType::F32 => {
            for (dst, value) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(samples) {
                dst.copy_from_slice(&value.to_ne_bytes());
            }
        }
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_color::{ColorMode, PixelFormat, SampleType};
    use photocraft_raster::Surface;

    #[test]
    fn span_certificates_keep_discrete_winners_and_antialias_coverage() {
        for origin in [-16_777_210, -3_999_000, -37, 0, 3_999_000, 16_777_210] {
            let out = Rect::new(origin, -3, origin + 601, 4);
            let ctx = Ctx { bounds: out, mode: ColorMode::Rgb, alpha: true };
            let src = Image::new(out, 4);
            for cell in [32.0, 33.25, 100.0, 300.0, 4096.0] {
                for seed in 0..8 {
                    let grid = Grid::new(&src, out, &ctx, cell, seed, true).unwrap();
                    for y in out.y0..out.y1 {
                        let cy = key(y, ctx.bounds.y0 as f32, cell);
                        for (cx, x0, x1) in runs(out, ctx.bounds.x0 as f32, cell) {
                            let ids = grid.neighbours(cx, cy).unwrap();
                            for dots in [false, true] {
                                let mut owners = vec![u32::MAX; (x1 - x0) as usize];
                                let mut depths = vec![-0.5; owners.len()];
                                let mut second_owners = vec![u32::MAX; owners.len()];
                                let mut second_depths = vec![-0.5; owners.len()];
                                if dots {
                                    certified_dot_span(&grid, &ids, x0, y, &mut owners, &mut depths, &mut second_owners, &mut second_depths).unwrap();
                                } else {
                                    certified_span::<false>(&grid, &ids, x0, y, &mut owners, &mut depths).unwrap();
                                }
                                for (offset, (&owner, &depth)) in owners.iter().zip(&depths).enumerate() {
                                    let x = x0 + offset as i32;
                                    let mut best = (if dots { -0.5 } else { -f32::MAX }, u32::MAX);
                                    // Scalar top two, as `pointillize_direct` keeps them.
                                    let mut runner = (-0.5f32, u32::MAX);
                                    for &i in &ids {
                                        let value = if dots { score::<true>(&grid.sites[i], x, y) } else { score::<false>(&grid.sites[i], x, y) };
                                        if value > best.0 {
                                            runner = best;
                                            best = (value, i as u32);
                                        } else if dots && value > runner.0 {
                                            runner = (value, i as u32);
                                        }
                                    }
                                    assert_eq!(owner, best.1, "x={x} y={y} cell={cell} seed={seed}");
                                    if dots && owner != u32::MAX {
                                        assert_eq!((depth + 0.5).clamp(0.0, 1.0).to_bits(), (best.0 + 0.5).clamp(0.0, 1.0).to_bits());
                                        // The runner-up that actually blends (owner and weight) is the scalar one.
                                        let effective = |owner: u32, depth: f32, second_owner: u32, second_depth: f32| {
                                            (second_owner != u32::MAX)
                                                .then(|| dot_blend_weight(depth, second_depth))
                                                .flatten()
                                                .map(|w| (owner, second_owner, w.to_bits()))
                                        };
                                        assert_eq!(
                                            effective(owner, depth, second_owners[offset], second_depths[offset]),
                                            effective(best.1, best.0, runner.1, runner.0),
                                            "runner-up x={x} y={y} cell={cell} seed={seed}"
                                        );
                                    } else if dots {
                                        assert_eq!(second_owners[offset], u32::MAX, "x={x} y={y} cell={cell} seed={seed}");
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn worker_encoding_is_surface_write_region_at_every_depth() {
        let values = [f32::NAN, f32::NEG_INFINITY, -100.0, -0.0, f32::from_bits(1), 0.5 / 65535.0, 0.5 / 255.0, 0.5, 1.0, 1.1, f32::INFINITY];
        let area = Rect::new(-17, -9, 281, 2);
        for mode in [ColorMode::Rgb, ColorMode::Grayscale, ColorMode::Cmyk, ColorMode::Lab] {
            for sample in [SampleType::U8, SampleType::U16, SampleType::F32] {
                for alpha in [false, true] {
                    let format = PixelFormat::new(mode, sample, alpha);
                    let data: Vec<_> = (0..area.width() as usize * area.height() as usize * format.channels()).map(|i| values[i % values.len()]).collect();
                    let mut surface = Surface::new(format);
                    surface.write_region(area, &data);
                    assert_eq!(encode(format, &data).unwrap(), surface.to_interleaved(area));
                }
            }
        }
    }

    #[test]
    fn optional_grid_rejects_unbounded_or_incomplete_scratch() {
        let area = Rect::new(0, 0, 100_000, 100_000);
        let ctx = Ctx { bounds: area, mode: ColorMode::Rgb, alpha: true };
        let image = Image { rect: area, ch: 4, data: Vec::new() };
        assert!(Grid::new(&image, area, &ctx, 2.0, 0, true).is_none());
        assert!(Grid::new_with(area, &ctx, 4, 2.0, 0, true, |_, _, _| false).is_none());
        assert!(Grid::new_with(area, &ctx, 0, 2.0, 0, true, |_, _, _| false).is_none());
        assert!(Grid::new_with(area, &ctx, MAXC + 1, 2.0, 0, true, |_, _, _| false).is_none());
        assert!(Grid::new_with(area, &ctx, 4, f32::INFINITY, 0, true, |_, _, _| false).is_none());
    }
}
