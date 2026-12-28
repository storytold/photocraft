//! File › Automate › Crop and Straighten Photos: find the photos on a flatbed scan, measure each
//! one's rotation, and cut them out upright.
//!
//! 1. **Background**: the median colour of the image border (a scanner lid is uniform).
//! 2. **Foreground**: pixels whose colour distance to the background exceeds a threshold chosen
//!    by Otsu's method (N. Otsu, *A Threshold Selection Method from Gray-Level Histograms*, IEEE
//!    SMC 1979) on a downsampled copy, then closed and opened morphologically (fills specks
//!    inside photos, drops dust) and split into 8-connected components; tiny ones are dropped.
//! 3. **Rotation**: the minimum-area enclosing rectangle of each component's convex hull
//!    (H. Freeman, R. Shapira, *Determining the Minimum-Area Encasing Rectangle for an
//!    Arbitrary Closed Curve*, CACM 1975: one side is collinear with a hull edge).
//! 4. The rectangle is measured again on the pixels of the full resolution that are photo, each side at the outermost
//!    one, so nothing of the photo is cut off; callers resample it upright.

/// A found photo: centre, size (long and short sides as measured along its own axes) and the
/// rotation (degrees, clockwise) that makes it upright.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FoundPhoto {
    pub center: [f64; 2],
    pub width: f64,
    pub height: f64,
    /// Angle of the photo's x axis in the scan (degrees, `-45..=45`).
    pub angle: f64,
    /// Area as a fraction of the scan.
    pub area: f64,
}

impl FoundPhoto {
    /// The four corners in the scan, clockwise from the photo's top-left.
    pub fn corners(&self) -> [[f64; 2]; 4] {
        let (s, c) = self.angle.to_radians().sin_cos();
        let (hw, hh) = (self.width / 2.0, self.height / 2.0);
        [(-hw, -hh), (hw, -hh), (hw, hh), (-hw, hh)].map(|(x, y)| [self.center[0] + c * x - s * y, self.center[1] + s * x + c * y])
    }
}

fn otsu(v: &[f32]) -> f32 {
    const B: usize = 256;
    let mut hist = [0f64; B];
    for x in v {
        hist[((x.clamp(0.0, 1.0)) * (B - 1) as f32) as usize] += 1.0;
    }
    let total: f64 = hist.iter().sum();
    let sum: f64 = hist.iter().enumerate().map(|(i, h)| i as f64 * h).sum();
    let (mut wb, mut sb, mut best, mut thr) = (0.0, 0.0, 0.0, 0usize);
    for (i, h) in hist.iter().enumerate() {
        wb += h;
        if wb == 0.0 {
            continue;
        }
        let wf = total - wb;
        if wf == 0.0 {
            break;
        }
        sb += i as f64 * h;
        let (mb, mf) = (sb / wb, (sum - sb) / wf);
        let between = wb * wf * (mb - mf) * (mb - mf);
        if between > best {
            best = between;
            thr = i;
        }
    }
    (thr as f32 + 0.5) / (B - 1) as f32
}

/// Grows (`dilate`) or shrinks a mask by `r` pixels. `outside` is what lies beyond the scan.
fn morph(w: usize, h: usize, m: &[bool], r: i64, dilate: bool, outside: bool) -> Vec<bool> {
    // Separable square structuring element.
    let pass = |src: &[bool], horizontal: bool| -> Vec<bool> {
        let mut out = vec![false; w * h];
        for y in 0..h {
            for x in 0..w {
                let mut acc = !dilate;
                for d in -r..=r {
                    let (xx, yy) = if horizontal { (x as i64 + d, y as i64) } else { (x as i64, y as i64 + d) };
                    let v = if xx < 0 || yy < 0 || xx >= w as i64 || yy >= h as i64 { outside } else { src[yy as usize * w + xx as usize] };
                    if dilate { acc |= v } else { acc &= v }
                }
                out[y * w + x] = acc;
            }
        }
        out
    };
    pass(&pass(m, true), false)
}

fn convex_hull(mut pts: Vec<[f64; 2]>) -> Vec<[f64; 2]> {
    pts.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    pts.dedup();
    if pts.len() < 3 {
        return pts;
    }
    let cross = |o: [f64; 2], a: [f64; 2], b: [f64; 2]| (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    let mut lower: Vec<[f64; 2]> = Vec::new();
    for p in &pts {
        while lower.len() >= 2 && cross(lower[lower.len() - 2], lower[lower.len() - 1], *p) <= 0.0 {
            lower.pop();
        }
        lower.push(*p);
    }
    let mut upper: Vec<[f64; 2]> = Vec::new();
    for p in pts.iter().rev() {
        while upper.len() >= 2 && cross(upper[upper.len() - 2], upper[upper.len() - 1], *p) <= 0.0 {
            upper.pop();
        }
        upper.push(*p);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

/// The centres of a photo's pixels along its edge (#29943). `cells` are the pixels of the working copy that show the
/// photo, each of `k` x `k` px. One that is only just covered by it is not among them, so the ones beside them are
/// searched too, but only for pixels that hang together with the photo and are no thin line: the rest is dust. Those `in_line`
/// belong to a dark line along the edge of the scan.
fn edge_pixels(
    cells: impl Iterator<Item = usize>,
    sw: usize,
    k: usize,
    [w, h]: [usize; 2],
    is_photo: impl Fn(usize, usize) -> bool,
    in_line: impl Fn(usize, usize) -> bool,
) -> Vec<[f64; 2]> {
    let sh = h.div_ceil(k);
    let around = |x: usize, y: usize, w: usize, h: usize| {
        (y.saturating_sub(1)..(y + 2).min(h)).flat_map(move |y| (x.saturating_sub(1)..(x + 2).min(w)).map(move |x| (x, y)))
    };
    let cells: std::collections::HashSet<(usize, usize)> = cells.map(|i| (i % sw, i / sw)).collect();
    // A cell at the edge of the scan has fewer than nine around it.
    let on_edge = |&&(x, y): &&(usize, usize)| around(x, y, sw, sh).filter(|cell| cells.contains(cell)).count() < 9;
    let edge: Vec<(usize, usize)> = cells.iter().filter(on_edge).copied().collect();
    let pixels = || edge.iter().flat_map(|&(x, y)| (y * k..(y * k + k).min(h)).flat_map(move |v| (x * k..(x * k + k).min(w)).map(move |u| (u, v))));
    // Noise makes a single pixel here and there, even a small group of them close together; a print in dots has a field
    // of them side by side, at least 13 of them within 12 px.
    let single = |x: usize, y: usize| is_photo(x, y) && around(x, y, w, h).filter(|&(x, y)| is_photo(x, y)).count() <= 2;
    let printed = |x: usize, y: usize| {
        (y.saturating_sub(12)..(y + 13).min(h))
            .flat_map(|y| (x.saturating_sub(12)..(x + 13).min(w)).map(move |x| (x, y)))
            .filter(|&(x, y)| single(x, y))
            .nth(12)
            .is_some()
    };
    let mut points: Vec<(usize, usize)> = pixels().filter(|&(x, y)| is_photo(x, y) && (!single(x, y) || printed(x, y))).collect();
    if points.is_empty() {
        points = pixels().filter(|&(x, y)| is_photo(x, y)).collect();
    }
    let beside: std::collections::HashSet<(usize, usize)> =
        edge.iter().flat_map(|&(x, y)| around(x, y, sw, sh)).filter(|&(x, y)| !cells.contains(&(x, y)) && !in_line(x, y)).collect();
    let solid = |x: usize, y: usize| around(x, y, w, h).all(|(x, y)| is_photo(x, y));
    let mut seen = std::collections::HashSet::new();
    let mut next = 0;
    while let Some(&(x, y)) = points.get(next) {
        next += 1;
        points.extend(
            around(x, y, w, h)
                .filter(|&(x, y)| beside.contains(&(x / k, y / k)) && is_photo(x, y) && around(x, y, w, h).any(|(x, y)| solid(x, y)) && seen.insert((x, y))),
        );
    }
    points.into_iter().map(|(x, y)| [x as f64 + 0.5, y as f64 + 0.5]).collect()
}

/// Minimum-area rectangle around a convex hull: (centre, width, height, angle in degrees).
fn min_rect(hull: &[[f64; 2]]) -> ([f64; 2], f64, f64, f64) {
    let mut best = (f64::MAX, [0.0, 0.0], 0.0, 0.0, 0.0);
    let n = hull.len();
    for i in 0..n {
        let (a, b) = (hull[i], hull[(i + 1) % n]);
        let th = (b[1] - a[1]).atan2(b[0] - a[0]);
        let (s, c) = th.sin_cos();
        let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        for p in hull {
            let (u, v) = (c * p[0] + s * p[1], -s * p[0] + c * p[1]);
            x0 = x0.min(u);
            x1 = x1.max(u);
            y0 = y0.min(v);
            y1 = y1.max(v);
        }
        let area = (x1 - x0) * (y1 - y0);
        if area < best.0 {
            let (cu, cv) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
            best = (area, [c * cu - s * cv, s * cu + c * cv], x1 - x0, y1 - y0, th.to_degrees());
        }
    }
    let (_, center, mut w, mut h, mut ang) = best;
    // Normalise to −45..45, swapping the sides when turning by 90°.
    while ang > 45.0 {
        ang -= 90.0;
        std::mem::swap(&mut w, &mut h);
    }
    while ang < -45.0 {
        ang += 90.0;
        std::mem::swap(&mut w, &mut h);
    }
    (center, w, h, ang)
}

/// Finds the photos on a scan given as straight RGBA rows (`w × h`). Photos are returned by
/// their highest corner, the highest photo first, and at the same height from left to right (#29947).
pub fn find_photos(w: usize, h: usize, rgba: &[[f32; 4]]) -> Vec<FoundPhoto> {
    if w < 8 || h < 8 {
        return Vec::new();
    }
    // Work on ≤ 800 px.
    let k = (w.max(h)).div_ceil(800).max(1);
    let (sw, sh) = (w.div_ceil(k), h.div_ceil(k));
    let mut small = vec![[0.0f32; 3]; sw * sh];
    let mut cnt = vec![0u32; sw * sh];
    for y in 0..h {
        for x in 0..w {
            let i = (y / k) * sw + x / k;
            let p = rgba[y * w + x];
            for c in 0..3 {
                small[i][c] += p[c];
            }
            cnt[i] += 1;
        }
    }
    for (p, c) in small.iter_mut().zip(&cnt) {
        for v in p.iter_mut() {
            *v /= (*c).max(1) as f32;
        }
    }
    // Background = per-channel median of the border.
    let mut border: Vec<[f32; 3]> = Vec::new();
    for x in 0..sw {
        border.push(small[x]);
        border.push(small[(sh - 1) * sw + x]);
    }
    for y in 0..sh {
        border.push(small[y * sw]);
        border.push(small[y * sw + sw - 1]);
    }
    let bg: [f32; 3] = std::array::from_fn(|c| {
        let mut v: Vec<f32> = border.iter().map(|p| p[c]).collect();
        v.sort_by(f32::total_cmp);
        v[v.len() / 2]
    });
    let distance = |p: &[f32]| (p.iter().zip(&bg).map(|(v, b)| (v - b).powi(2)).sum::<f32>() / 3.0).sqrt();
    let dist: Vec<f32> = small.iter().map(|p| distance(p)).collect();
    let thr = otsu(&dist).max(0.04);
    let dark: Vec<bool> = dist.iter().map(|d| *d > thr).collect();
    let r = ((sw.max(sh) / 200) as i64).max(1);
    let grown = morph(sw, sh, &dark, r, true, false);
    let opened = |m: &[bool]| morph(sw, sh, &morph(sw, sh, m, 1, false, false), 1, true, false);
    // A photo may go on beyond the scan's edge: shrinking back must not take it off there. A dark line along the edge,
    // such as the shadow of the lid, does go: a cell at the edge stays only where the photo goes on straight inwards.
    let whole = opened(&morph(sw, sh, &grown, r, false, true));
    let inner = opened(&morph(sw, sh, &grown, r, false, false));
    let inwards = |v: usize, len: usize| if len > 2 * r as usize { v.clamp(r as usize, len - 1 - r as usize) } else { v };
    let goes_on = |x: usize, y: usize| inner[inwards(y, sh) * sw + inwards(x, sw)];
    let mask: Vec<bool> = (0..sw * sh).map(|i| whole[i] && goes_on(i % sw, i / sw)).collect();
    // The widest line that goes has two cells more than `r`. It is dark all the way to the edge, unlike the gap beside a photo.
    let to_edge = |out: usize, cell: &dyn Fn(usize) -> usize| out < r as usize + 2 && (1..=out).all(|i| dark[cell(i)]);
    // A band a cell or more in from the edge is no less one: where the photo touches the edge it is dark beside the photo
    // but dropped by the closing and opening, or it is the cell next to such a one.
    let dropped =
        |x: i64, y: i64| x >= 0 && y >= 0 && x < sw as i64 && y < sh as i64 && dark[y as usize * sw + x as usize] && !mask[y as usize * sw + x as usize];
    let in_line = |x: usize, y: usize| {
        let at = y * sw + x;
        let near = x.min(sw - 1 - x).min(y).min(sh - 1 - y) < r as usize + 2;
        !goes_on(x, y)
            && (to_edge(x, &|i| at - i)
                || to_edge(sw - 1 - x, &|i| at + i)
                || to_edge(y, &|i| at - i * sw)
                || to_edge(sh - 1 - y, &|i| at + i * sw)
                || (near && (-1..=1).any(|dy| (-1..=1).any(|dx| dropped(x as i64 + dx, y as i64 + dy)))))
    };
    // The closing also joins such a line to a photo a little away from the edge, over the background between them, and the
    // line then goes on like the photo. It is no part of it: it is dark from the cell to the edge, no wider than the widest
    // line, has background and then more dark straight inwards, and goes on along the edge, dark at the same depth, to both
    // ends of it: a lid shadow does, a dark strip of a photo beside a light stripe in it does not. How long the background
    // is does not matter, since a light spot in the photo's side makes it longer where the closing still fills it. `at(d)` is
    // the cell `d` cells inwards (`d` < 0: towards the edge); `out` cells lie between the cell and the edge, `room` beyond it.
    // `lane(j)` is the cell `j` cells along the edge at the same depth, with `ends` of them back and forward.
    let line_to = |out: usize, room: usize, at: &dyn Fn(i64) -> usize, lane: &dyn Fn(i64) -> usize, ends: [usize; 2]| {
        let line = r as usize + 2;
        if out >= line || !(0..=out as i64).all(|d| dark[at(-d)]) {
            return false;
        }
        let run = (1..=room as i64).take_while(|&d| dark[at(d)]).take(line).count();
        let gap = (1 + run as i64..=room as i64).take_while(|&d| !dark[at(d)]).count();
        out + 1 + run <= line && gap > 0 && 1 + run + gap <= room && (1..=ends[0] as i64).all(|j| dark[lane(-j)]) && (1..=ends[1] as i64).all(|j| dark[lane(j)])
    };
    let edge_line = |x: usize, y: usize| {
        let (xi, yi, swi) = (x as i64, y as i64, sw as i64);
        let down = |j: i64| ((yi + j) * swi + xi) as usize;
        let across = |j: i64| (yi * swi + xi + j) as usize;
        line_to(x, sw - 1 - x, &|d| (yi * swi + xi + d) as usize, &down, [y, sh - 1 - y])
            || line_to(sw - 1 - x, x, &|d| (yi * swi + xi - d) as usize, &down, [y, sh - 1 - y])
            || line_to(y, sh - 1 - y, &|d| ((yi + d) * swi + xi) as usize, &across, [x, sw - 1 - x])
            || line_to(sh - 1 - y, y, &|d| ((yi - d) * swi + xi) as usize, &across, [x, sw - 1 - x])
    };
    // Connected components (8-connected).
    let mut label = vec![u32::MAX; sw * sh];
    let mut comps: Vec<Vec<usize>> = Vec::new();
    for s in 0..sw * sh {
        if !mask[s] || label[s] != u32::MAX {
            continue;
        }
        let id = comps.len() as u32;
        let mut stack = vec![s];
        label[s] = id;
        let mut px = Vec::new();
        while let Some(i) = stack.pop() {
            px.push(i);
            let (x, y) = ((i % sw) as i64, (i / sw) as i64);
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let (xx, yy) = (x + dx, y + dy);
                    if xx < 0 || yy < 0 || xx >= sw as i64 || yy >= sh as i64 {
                        continue;
                    }
                    let j = yy as usize * sw + xx as usize;
                    if mask[j] && label[j] == u32::MAX {
                        label[j] = id;
                        stack.push(j);
                    }
                }
            }
        }
        comps.push(px);
    }
    let total = (sw * sh) as f64;
    let mut out: Vec<FoundPhoto> = comps
        .iter()
        .filter(|c| c.len() as f64 > total * 0.01)
        .map(|c| {
            let is_photo = |x: usize, y: usize| rgba.get(y * w + x).is_some_and(|p| distance(p) > thr);
            // Without what was only filled in between the photo and the edge of the scan, a line along that edge, or a speck.
            let shown = c.iter().copied().filter(|&i| dist[i] > thr && !edge_line(i % sw, i / sw));
            let hull = convex_hull(edge_pixels(shown, sw, k, [w, h], is_photo, in_line));
            let (center, wd, ht, ang) = min_rect(&hull);
            // From the centres of the outermost pixels to their edges.
            FoundPhoto { center, width: wd + 1.0, height: ht + 1.0, angle: ang, area: c.len() as f64 / total }
        })
        .collect();
    // Two photos are at the same height when the measurement can't tell them apart: within a pixel of the working copy.
    let top = |p: &FoundPhoto| p.corners().iter().map(|c| c[1]).fold(f64::MAX, f64::min);
    out.sort_by(|a, b| top(a).total_cmp(&top(b)));
    let mut from = 0;
    while from < out.len() {
        let row = out[from..].partition_point(|p| top(p) < top(&out[from]) + k as f64).max(1);
        out[from..from + row].sort_by(|a, b| a.center[0].total_cmp(&b.center[0]));
        from += row;
    }
    out
}

#[cfg(test)]
#[path = "scancrop_order_tests.rs"]
mod scancrop_order_tests;

#[cfg(test)]
#[path = "scancrop_size_tests.rs"]
mod scancrop_size_tests;
#[cfg(test)]
mod tests {
    use super::*;

    /// A scan: white background with rotated textured rectangles.
    fn scan(w: usize, h: usize, photos: &[FoundPhoto]) -> Vec<[f32; 4]> {
        let mut px = vec![[0.97f32, 0.97, 0.96, 1.0]; w * h];
        for (k, p) in photos.iter().enumerate() {
            let (s, c) = p.angle.to_radians().sin_cos();
            for y in 0..h {
                for x in 0..w {
                    let (dx, dy) = (x as f64 + 0.5 - p.center[0], y as f64 + 0.5 - p.center[1]);
                    let (u, v) = (c * dx + s * dy, -s * dx + c * dy);
                    if u.abs() < p.width / 2.0 && v.abs() < p.height / 2.0 {
                        let t = ((u * 0.05).sin() * (v * 0.07).cos()) as f32;
                        px[y * w + x] = [0.3 + 0.2 * t, 0.2 + 0.1 * k as f32, 0.5 - 0.2 * t, 1.0];
                    }
                }
            }
        }
        px
    }

    #[test]
    fn finds_rotated_photos_in_reading_order() {
        let truth = [
            FoundPhoto { center: [150.0, 120.0], width: 180.0, height: 120.0, angle: 7.0, area: 0.0 },
            FoundPhoto { center: [450.0, 130.0], width: 160.0, height: 130.0, angle: -12.0, area: 0.0 },
            FoundPhoto { center: [300.0, 330.0], width: 220.0, height: 110.0, angle: 3.0, area: 0.0 },
        ];
        let (w, h) = (600, 440);
        let found = find_photos(w, h, &scan(w, h, &truth));
        assert_eq!(found.len(), 3, "{found:?}");
        for (f, t) in found.iter().zip(&truth) {
            assert!((f.angle - t.angle).abs() < 1.0, "{f:?} vs {t:?}");
            assert!((f.center[0] - t.center[0]).abs() < 3.0 && (f.center[1] - t.center[1]).abs() < 3.0, "{f:?}");
            assert!((f.width - t.width).abs() < 6.0 && (f.height - t.height).abs() < 6.0, "{f:?}");
        }
        // Corners are consistent with the centre.
        let c = found[0].corners();
        let mid = [(c[0][0] + c[2][0]) / 2.0, (c[0][1] + c[2][1]) / 2.0];
        assert!((mid[0] - found[0].center[0]).abs() < 1e-9);
        assert!(find_photos(w, h, &vec![[1.0, 1.0, 1.0, 1.0]; w * h]).is_empty());
    }
}
