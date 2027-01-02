//! File › Automate › Crop and Straighten Photos: find the photos on a flatbed scan, measure each
//! one's rotation, and cut them out upright.
//!
//! 1. **Background**: the median colour of the image border (a scanner lid is uniform).
//! 2. **Foreground**: on a downsampled copy, remove border shadows at the minimum contrast and
//!    group the remaining foreground into candidates, closing small gaps and opening the mask to
//!    drop dust. Choose a threshold for each candidate with Otsu's method (N. Otsu, *A Threshold
//!    Selection Method from Gray-Level Histograms*, IEEE SMC 1979), treating the rest of the scan
//!    as background. Keep the scan-wide cut unless the candidate holds a print-sized region that
//!    cut leaves out. A light print that one cut still leaves out, because a soft margin joins it
//!    to a darker print, becomes a candidate of its own. Clean each candidate again and use the
//!    same threshold on the working copy and at full resolution.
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

const MIN_CONTRAST: f32 = 0.04;

type Histogram = [f64; 256];

fn bin(distance: f32) -> usize {
    (distance.clamp(0.0, 1.0) * 255.0) as usize
}

fn histogram(dist: &[f32]) -> Histogram {
    let mut hist = [0.0; 256];
    for &d in dist {
        hist[bin(d)] += 1.0;
    }
    hist
}

/// Which pixels an Otsu split keeps: those in a bin above the last one it put on the background side, and
/// beyond the minimum contrast. The working copy and the full resolution both ask this, so a pixel is on the
/// same side of it in both.
#[derive(Clone, Copy)]
struct Cut(usize);

impl Cut {
    const FLOOR: Cut = Cut(0);

    fn keeps(self, distance: f32) -> bool {
        bin(distance) > self.0 && distance > MIN_CONTRAST
    }
}

fn otsu(hist: &Histogram) -> Cut {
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
    Cut(thr)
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

/// Whether a point lies in a convex polygon, whichever way it winds.
fn inside(hull: &[[f64; 2]], p: [f64; 2]) -> bool {
    let side = |i: usize| {
        let (a, b) = (hull[i], hull[(i + 1) % hull.len()]);
        (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
    };
    hull.len() >= 3 && ((0..hull.len()).all(|i| side(i) >= 0.0) || (0..hull.len()).all(|i| side(i) <= 0.0))
}

/// The centres of a photo's pixels along its edge (#29943). `cells` are the pixels of the working copy that show the
/// photo, each of `k` x `k` px. One that is only just covered by it is not among them, so the ones beside them are
/// searched too, but only for pixels that hang together with the photo and are no thin line: the rest is dust.
fn edge_pixels(cells: impl Iterator<Item = usize>, sw: usize, k: usize, [w, h]: [usize; 2], is_photo: impl Fn(usize, usize) -> bool) -> Vec<[f64; 2]> {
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
    let beside: std::collections::HashSet<(usize, usize)> = edge.iter().flat_map(|&(x, y)| around(x, y, sw, sh)).filter(|cell| !cells.contains(cell)).collect();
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

/// How many pixels are cut off at the left, right, top and bottom edge of the scan, for every pixel along that edge: a dark
/// line there, such as the shadow of the lid, whose far side is at most `r + 2` pixels of the working copy away. `dark` is
/// that copy, of which a pixel is `k` px wide.
///
/// A dark strip of a photo beside a light one can look the same. What tells the line is that it goes on for a while without
/// a photo close behind it, and does not lie between the two ends of a photo's frame, or that it goes along nearly the whole
/// edge. What does not go on like that may be a part of a photo and stays.
///
/// The line is cut off along that edge, as far as light pixels lie between it and a photo. Where a photo reaches it, its
/// colour tells whether the line is seen there, or the photo hides it and goes on to the edge.
fn edge_lines(
    dark: &[bool],
    [w, h]: [usize; 2],
    k: usize,
    r: usize,
    colour: impl Fn(usize, usize) -> [f32; 3],
    is_photo: impl Fn(usize, usize) -> bool,
) -> [Vec<usize>; 4] {
    let (sw, sh, most) = (w.div_ceil(k), h.div_ceil(k), r + 2);
    [(false, false), (false, true), (true, false), (true, true)].map(|(across, far)| {
        let (length, depth) = if across { (w, h) } else { (h, w) };
        // The pixel `along` the edge and `deep` from it, on a scan of this depth.
        let place = |along: usize, deep: usize, depth: usize| {
            let deep = if far { depth - 1 - deep } else { deep };
            if across { (along, deep) } else { (deep, along) }
        };
        let photo_at = |along: usize, deep: usize| {
            let (x, y) = place(along, deep, depth);
            is_photo(x, y)
        };
        let (cells, deep_cells) = if across { (sw, sh) } else { (sh, sw) };
        let dark_at = |along: usize, deep: usize| {
            let (x, y) = place(along, deep, deep_cells);
            dark[y * sw + x]
        };
        // For each pixel of the working copy along the edge the first dark run inwards: where it ends, whether no photo is
        // close behind it, and whether nothing is behind it but a shadow at the opposite edge. Longer ones are a photo, or
        // a line at the next edge when they go all the way.
        let (mut runs, mut long, mut photo) = (vec![None; cells], vec![], vec![false; cells]);
        for cell in 0..cells {
            let rows = cell * k..(cell * k + k).min(length);
            let line_at = |deep: &usize| rows.clone().filter(|along| photo_at(*along, *deep)).count() * 2 >= rows.len();
            let Some(start) = (0..(most * k).min(depth)).find(line_at) else { continue };
            let end = (start..depth).find(|deep| !line_at(deep)).unwrap_or(depth);
            // The first pixel of the working copy that has nothing of the run. Its pixels are counted from the left and the
            // top, so the last one can be narrower.
            let behind = if far { deep_cells - (depth - end) / k } else { end.div_ceil(k) };
            let nothing = |to: usize| !(behind..to.min(deep_cells)).any(|deep| dark_at(cell, deep));
            if end > most * k {
                long.push(cell);
                photo[cell] = end + most * k < depth;
            } else {
                runs[cell] = Some((end, nothing(behind + 2 * r + 1), nothing(deep_cells.saturating_sub(3 * r))));
            }
        }
        let widest = |cells: &[usize]| cells.iter().filter_map(|cell| runs[*cell]).map(|(end, ..)| end).max().unwrap_or(0);
        let all: Vec<usize> = (0..cells).filter(|cell| runs[*cell].is_some()).collect();
        let mut width = if all.len() * 10 >= cells * 9 { widest(&all) } else { 0 };
        let free: Vec<usize> = all.iter().copied().filter(|cell| runs[*cell].is_some_and(|(_, free, _)| free)).collect();
        for part in free.chunk_by(|a, b| b - a <= most) {
            let (Some(first), Some(last)) = (part.first(), part.last()) else { continue };
            let framed = photo[first.saturating_sub(most)..*first].contains(&true) && photo[last + 1..cells.min(last + 1 + most)].contains(&true);
            let clear = part.iter().filter(|cell| runs[**cell].is_some_and(|(.., clear)| clear)).count();
            // The corner of a turned photo at the edge has nothing behind it either, but only for a few pixels, or it gets
            // wider from one to the next.
            let narrowest = part.iter().filter_map(|cell| runs[*cell]).map(|(end, ..)| end).min().unwrap_or(0);
            let even = widest(part) - narrowest <= k;
            if part.len() >= if even { most } else { 3 * most } && (!framed || clear > 2) {
                width = width.max(widest(part));
            }
        }
        if width == 0 {
            return vec![0; length];
        }
        // It is not equally wide everywhere.
        let zone = (width + k).min(depth);
        let mut cut: Vec<usize> = (0..length).map(|along| (0..zone).rev().find(|deep| !photo_at(along, *deep)).unwrap_or(0)).collect();
        let mean = |cells: &[usize], deep: std::ops::Range<usize>, include_background: bool| {
            // Equal solid colours should tie even when the line and print have different sample counts.
            let (mut sum, mut count) = ([0.0f64; 3], 0.0f64);
            for (along, deep) in
                cells.iter().flat_map(|cell| cell * k..(cell * k + k).min(length)).flat_map(|along| deep.clone().map(move |deep| (along, deep)))
            {
                let (x, y) = place(along, deep, depth);
                if include_background || is_photo(x, y) {
                    sum.iter_mut().zip(colour(x, y)).for_each(|(sum, v)| *sum += f64::from(v));
                    count += 1.0;
                }
            }
            (count > 0.0).then(|| sum.map(|sum| (sum / count) as f32))
        };
        let apart = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum::<f32>();
        let Some(line) = mean(if free.is_empty() { &all } else { &free }, 0..width.min(k), true) else { return cut };
        for reached in long.chunk_by(|a, b| b - a == 1) {
            let (Some(first), Some(last)) = (reached.first(), reached.last()) else { continue };
            // A working pixel at the print's edge can include some of the scanner background.
            let Some(photo) = mean(reached, zone..(zone + k).min(depth), false) else { continue };
            // Its outermost row can lie in the next pixel of the working copy, which is mostly background.
            for (along, cut) in cut.iter_mut().enumerate().take((last + 2) * k).skip(first.saturating_sub(1) * k) {
                let is_line = |deep: &usize| {
                    let (x, y) = place(along, *deep, depth);
                    !is_photo(x, y) || apart(colour(x, y), line) < apart(colour(x, y), photo)
                };
                *cut = (*cut).max((0..width).take_while(is_line).count());
            }
        }
        cut
    })
}

/// Minimum printed short side of a photo in inches (#29942). Applied to the short side of the
/// fitted rectangle; only 4:3 photos were measured (between 0.42 and 0.45 inches on the short side).
pub const MIN_PHOTO_SHORT_SIDE_INCHES: f64 = 0.435;

/// Close gaps and remove dust on the working copy, then group the remaining pixels.
fn components(sw: usize, sh: usize, dark: &[bool], r: i64) -> Vec<Vec<usize>> {
    let opened = |m: &[bool]| morph(sw, sh, &morph(sw, sh, m, 1, false, false), 1, true, false);
    let mut mask = if r == 0 {
        opened(dark)
    } else {
        let grown = morph(sw, sh, dark, r, true, false);
        // A photo may go on beyond the scan's edge: shrinking back must not take it off there.
        opened(&morph(sw, sh, &grown, r, false, true))
    };
    // Connected components (8-connected).
    let mut comps: Vec<Vec<usize>> = Vec::new();
    for s in 0..sw * sh {
        if !mask[s] {
            continue;
        }
        let mut stack = vec![s];
        mask[s] = false;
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
                    if mask[j] {
                        mask[j] = false;
                        stack.push(j);
                    }
                }
            }
        }
        comps.push(px);
    }
    comps
}

/// Run the second cleanup in a padded box, with the original boundary only at the scan edge.
fn clean_candidate(c: &[usize], dist: &[f32], cut: Cut, [sw, sh]: [usize; 2], r: i64) -> Vec<Vec<usize>> {
    let (mut x0, mut y0, mut x1, mut y1) = (sw, sh, 0, 0);
    for &i in c {
        let (x, y) = (i % sw, i / sw);
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    let pad = r as usize + 1;
    let (x0, y0) = (x0.saturating_sub(pad), y0.saturating_sub(pad));
    let (w, h) = ((x1 + 1 + pad).min(sw) - x0, (y1 + 1 + pad).min(sh) - y0);
    let mut foreground = vec![false; w * h];
    for &i in c {
        foreground[(i / sw - y0) * w + i % sw - x0] = cut.keeps(dist[i]);
    }
    let mut comps = components(w, h, &foreground, r);
    for c in &mut comps {
        for i in c {
            *i = (y0 + *i / w) * sw + x0 + *i % w;
        }
    }
    comps
}

/// Finds the photos on a scan given as straight RGBA rows (`w × h`), using the default 72 ppi
/// minimum printed photo size ([`MIN_PHOTO_SHORT_SIDE_INCHES`]). Photos are returned by their
/// highest corner, the highest photo first, and at the same height from left to right (#29947).
pub fn find_photos(w: usize, h: usize, rgba: &[[f32; 4]]) -> Vec<FoundPhoto> {
    find_photos_with_min_short_side(w, h, rgba, MIN_PHOTO_SHORT_SIDE_INCHES * 72.0)
}

/// Finds the photos on a scan given as straight RGBA rows (`w × h`), keeping only photos whose
/// short side is at least `min_short_side` pixels. Photos are returned by their highest corner,
/// the highest photo first, and at the same height from left to right (#29947).
pub fn find_photos_with_min_short_side(w: usize, h: usize, rgba: &[[f32; 4]], min_short_side: f64) -> Vec<FoundPhoto> {
    if w < 8 || h < 8 {
        return Vec::new();
    }
    let min_short_side = if min_short_side.is_nan() { 0.0 } else { min_short_side.max(0.0) };
    // Work on ≤ 800 px.
    let k = (w.max(h)).div_ceil(800).max(1);
    let (sw, sh) = (w.div_ceil(k), h.div_ceil(k));
    // The working copy of these colours.
    let shrink = |colour: &dyn Fn(usize, usize) -> [f32; 3]| {
        let mut small = vec![[0.0f32; 3]; sw * sh];
        let mut cnt = vec![0u32; sw * sh];
        for y in 0..h {
            for x in 0..w {
                let i = (y / k) * sw + x / k;
                small[i].iter_mut().zip(colour(x, y)).for_each(|(sum, v)| *sum += v);
                cnt[i] += 1;
            }
        }
        for (p, c) in small.iter_mut().zip(&cnt) {
            p.iter_mut().for_each(|v| *v /= (*c).max(1) as f32);
        }
        small
    };
    let scanned = |x: usize, y: usize| {
        let [r, g, b, _] = rgba[y * w + x];
        [r, g, b]
    };
    let small = shrink(&scanned);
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
    let r = ((sw.max(sh) / 200) as i64).max(1);
    // Find shadows at the same contrast as the candidates, before closing can attach a faint band to a print.
    let dark: Vec<bool> = dist.iter().map(|d| Cut::FLOOR.keeps(*d)).collect();
    let [left, right, top, bottom] = edge_lines(&dark, [w, h], k, r as usize, scanned, |x, y| Cut::FLOOR.keeps(distance(&scanned(x, y))));
    let cut_off = |x: usize, y: usize| x < left[y] || w - 1 - x < right[y] || y < top[x] || h - 1 - y < bottom[x];
    let dist: Vec<f32> = shrink(&|x, y| if cut_off(x, y) { bg } else { scanned(x, y) }).iter().map(|p| distance(p)).collect();
    let total = dist.len() as f64;
    // A shadow at the edge that is too wide for a line is no photo either. A compact component that lies wholly within the
    // strip, no longer along the edge than twice its depth there, is shaped like a small photo and not like the lid's shadow,
    // which runs along the edge: it goes on to the size check.
    let strip = 3 * r as usize;
    let is_shadow = |c: &[usize]| {
        let (mut x0, mut x1, mut y0, mut y1) = (usize::MAX, 0usize, usize::MAX, 0usize);
        for &i in c {
            let (x, y) = (i % sw, i / sw);
            x0 = x0.min(x);
            x1 = x1.max(x);
            y0 = y0.min(y);
            y1 = y1.max(y);
        }
        if c.is_empty() {
            return false;
        }
        let (across_x, across_y) = (x1 - x0 + 1, y1 - y0 + 1);
        // Whether the component lies within the strip of an edge, its depth there and its length along the edge.
        [
            (x1 < strip, across_x, across_y),
            (sw - 1 - x0 < strip, across_x, across_y),
            (y1 < strip, across_y, across_x),
            (sh - 1 - y0 < strip, across_y, across_x),
        ]
        .iter()
        .any(|&(inside, depth, along)| inside && along > 2 * depth)
    };
    // For a hull with axis-aligned extents W and H, the fitted rectangle has area at most W * H,
    // so its short side is at most sqrt(W * H). Adding 1 px to that side is covered by adding
    // 1 px to both extents, since (W + 1) * (H + 1) >= (sqrt(W * H) + 1)^2.
    // Use the component's cell counts padded by one working cell on each side for `edge_pixels`.
    // These counts cover the hull extents including that extra pixel.
    let could_fit = |c: &[usize]| {
        let (mut x0, mut x1, mut y0, mut y1) = (usize::MAX, 0usize, usize::MAX, 0usize);
        for &i in c {
            let (x, y) = (i % sw, i / sw);
            x0 = x0.min(x);
            x1 = x1.max(x);
            y0 = y0.min(y);
            y1 = y1.max(y);
        }
        x0 <= x1 && (((x1 - x0 + 3) * (y1 - y0 + 3)) as f64).sqrt() * (k as f64) >= min_short_side
    };
    // A region that could be a print: not a line or a margin, which is gone when shrunk by the width of a shadow.
    let print_sized = |c: &[usize]| {
        let mut mask = vec![false; dist.len()];
        c.iter().for_each(|&i| mask[i] = true);
        could_fit(c) && !is_shadow(c) && morph(sw, sh, &mask, strip as i64, false, false).contains(&true)
    };
    let scan_cut = otsu(&histogram(&dist));
    let dark: Vec<bool> = dist.iter().map(|d| scan_cut.keeps(*d)).collect();
    let mut found = vec![false; dist.len()];
    for c in components(sw, sh, &dark, r).iter().filter(|c| could_fit(c) && !is_shadow(c)) {
        c.iter().for_each(|&i| found[i] = true);
    }
    // Look for light prints even when the scan-wide cut puts them on the background side (#29945).
    let dark: Vec<bool> = dist.iter().map(|d| Cut::FLOOR.keeps(*d)).collect();
    let closed: Vec<_> = components(sw, sh, &dark, r).into_iter().filter(|c| could_fit(c)).collect();
    let mut owner = vec![None; dist.len()];
    for (id, c) in closed.iter().enumerate() {
        c.iter().for_each(|&i| owner[i] = Some(id));
    }
    let mut candidates: Vec<Vec<usize>> = closed;
    let mut out = Vec::new();
    let mut id = 0;
    while id < candidates.len() {
        let c = candidates[id].clone();
        let mut hist = [0.0; 256];
        hist[0] = (dist.len() - c.len()) as f64;
        for &i in &c {
            hist[bin(dist[i])] += 1.0;
        }
        let local_cut = otsu(&hist);
        // Keep the scan-wide result unless the candidate holds a region of its own that it left out: a light print
        // (or the light part of one). Soft margins, bands and dust are too small for that; they stay out of the print.
        let missed: Vec<bool> = {
            let mut missed = vec![false; dist.len()];
            c.iter().filter(|&&i| owner[i] == Some(id) && Cut::FLOOR.keeps(dist[i]) && !found[i]).for_each(|&i| missed[i] = true);
            missed
        };
        let has_missed_print = components(sw, sh, &missed, r).iter().any(|m| print_sized(m));
        let cut = if has_missed_print { local_cut } else { scan_cut };
        let mut hulls = Vec::new();
        // Clean each candidate on its own so closing cannot join the separated prints again.
        for c in clean_candidate(&c, &dist, cut, [sw, sh], r) {
            if !could_fit(&c) || is_shadow(&c) {
                continue;
            }
            let stays_in_candidate = |i: usize| owner[i].is_none_or(|other| other == id);
            let is_photo = |x: usize, y: usize| !cut_off(x, y) && stays_in_candidate((y / k) * sw + x / k) && cut.keeps(distance(&scanned(x, y)));
            let shown = c.iter().copied().filter(|&i| owner[i] == Some(id) && cut.keeps(dist[i]));
            let hull = convex_hull(edge_pixels(shown, sw, k, [w, h], is_photo));
            if hull.is_empty() {
                continue;
            }
            let (center, wd, ht, ang) = min_rect(&hull);
            // From the centres of the outermost pixels to their edges.
            let (width, height) = (wd + 1.0, ht + 1.0);
            if width.min(height) < min_short_side {
                continue;
            }
            out.push(FoundPhoto { center, width, height, angle: ang, area: c.len() as f64 / total });
            hulls.push(hull);
        }
        // One cut cannot keep prints of three contrasts: a light print joined to a darker one (by a soft margin touching
        // both, say) is on the background side of it. It is a candidate of its own, with a cut of its own, unless it lies
        // within a print, like a light patch in a dark print.
        let rest: Vec<bool> = {
            let mut rest = vec![false; dist.len()];
            c.iter().filter(|&&i| owner[i] == Some(id) && Cut::FLOOR.keeps(dist[i]) && !cut.keeps(dist[i])).for_each(|&i| rest[i] = true);
            rest
        };
        if !hulls.is_empty() {
            for region in components(sw, sh, &rest, r).into_iter().filter(|m| print_sized(m)) {
                let n = region.len() as f64;
                let middle = region.iter().fold([0.0, 0.0], |sum, i| [sum[0] + (i % sw) as f64, sum[1] + (i / sw) as f64]);
                let middle = [(middle[0] / n + 0.5) * k as f64, (middle[1] / n + 0.5) * k as f64];
                if hulls.iter().any(|hull| inside(hull, middle)) {
                    continue;
                }
                let child: Vec<usize> = region.into_iter().filter(|&i| owner[i] == Some(id) && !cut.keeps(dist[i])).collect();
                let next = candidates.len();
                child.iter().for_each(|&i| owner[i] = Some(next));
                candidates.push(child);
            }
        }
        id += 1;
    }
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
