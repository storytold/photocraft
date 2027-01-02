//! The min cut of an 8-connected grid by push/relabel on the grid itself.
//!
//! The same algorithm as [`super::maxflow`]'s push/relabel, for the case that takes nearly all of
//! Quick Selection's time: a large grid where every pixel has links and a terminal. A pixel's
//! eight residual capacities lie side by side and its neighbours are at fixed offsets, where the
//! general graph follows a list through one cache line per link. The smallest source side of the
//! minimum cuts is unique, so the labels are the general solver's.

use super::{HARD_FG, NB, RgbImage, d2};

/// Residual capacities at or below this count as saturated, as in [`super::maxflow`].
const EPS: f32 = 1e-5;
/// Distance of a pixel no path leads to the sink from.
const FAR: u32 = u32::MAX;
/// How many discharges go between asks whether to stop.
const CANCEL_EVERY: usize = 1024;

/// The distances are taken anew each time one pixel in this many has looked at its links: they
/// cost less here than the wandering of excess that follows stale ones.
const RELABEL: usize = 4;

/// One pixel of the grid, which has a border of pixels without capacities, so that every
/// neighbour exists. Link `k` leads along [`NB`]'s entry `k / 2`, backwards when `k` is odd: the
/// other direction of a link is `k ^ 1` at its other end.
#[derive(Clone, Copy, Default)]
struct Pixel {
    links: [f32; 8],
    sink: f32,
}

/// The labels (`true`: foreground) of [`super::grid_cut_cancellable`]; `None` when cancelled.
/// `Some(None)`: a capacity is negative or not a number, which this solver is not for.
pub(super) fn cut(
    img: &RgbImage,
    cost_fg: &[f32],
    cost_bg: &[f32],
    fixed: &[u8],
    weight: &(impl Fn(f32) -> f32 + Sync),
    cancel: &dyn Fn() -> bool,
) -> Option<Option<Vec<bool>>> {
    let (w, h) = (img.w, img.h);
    let stride = w + 2;
    let offsets = [1isize, stride as isize, stride as isize + 1, stride as isize - 1];
    let at = |i: usize, k: usize| i.wrapping_add_signed(if k.is_multiple_of(2) { offsets[k / 2] } else { -offsets[k / 2] });
    let free = |i: usize| fixed[i] == super::FREE;

    // Each pixel's forward links; the weights are most of the work of building the grid.
    let mut forward = vec![[0.0f32; 4]; w * h];
    crate::photo_util::par_rows(&mut forward, w, 1, |y, row| {
        for (x, links) in row.iter_mut().enumerate() {
            let i = y * w + x;
            for (link, (dx, dy, len)) in links.iter_mut().zip(NB) {
                let (nx, ny) = (x as i32 + dx, y as i32 + dy);
                if nx < 0 || nx as usize >= w || ny as usize >= h {
                    continue;
                }
                let j = ny as usize * w + nx as usize;
                if free(i) || free(j) {
                    *link = weight(d2(img.px[i], img.px[j])) / len;
                }
            }
        }
    });
    let mut grid = vec![Pixel::default(); stride * (h + 2)];
    // What each pixel can take from the source, less what it can give to the sink: what goes
    // straight from one to the other is not worth pushing. Added up in the order and precision of
    // [`super::maxflow::Graph::add_tweights`], so that a tie is a tie in both solvers.
    let mut terminal = vec![0.0f32; grid.len()];
    let add = |net: &mut f32, source: f32, sink: f32| *net = if *net > 0.0 { (source + *net) - sink } else { source - (sink - *net) };
    let mut usable = true;
    for i in (0..w * h).filter(|&i| free(i)) {
        usable &= cost_bg[i].is_finite() && cost_fg[i].is_finite();
        add(&mut terminal[(i / w + 1) * stride + i % w + 1], cost_bg[i], cost_fg[i]);
    }
    for y in 0..h {
        for x in 0..w {
            let (i, p) = (y * w + x, (y + 1) * stride + x + 1);
            for (k, &link) in forward[i].iter().enumerate() {
                if link == 0.0 {
                    continue;
                }
                usable &= link.is_finite() && link > 0.0;
                let q = at(p, k * 2);
                let j = i.wrapping_add(q).wrapping_sub(p).wrapping_sub(2 * (q / stride - p / stride));
                // A link to a fixed pixel is a terminal capacity of its free end.
                let mut fixed_link = |free_end: usize, other: usize| {
                    if fixed[other] == HARD_FG { add(&mut terminal[free_end], link, 0.0) } else { add(&mut terminal[free_end], 0.0, link) }
                };
                match (free(i), free(j)) {
                    (true, true) => {
                        grid[p].links[k * 2] = link;
                        grid[q].links[k * 2 + 1] = link;
                    }
                    (true, false) => fixed_link(p, j),
                    (false, true) => fixed_link(q, i),
                    (false, false) => {}
                }
            }
        }
    }
    if cancel() {
        return None;
    }
    if !usable || !terminal.iter().all(|net| net.is_finite()) {
        return Some(None);
    }
    for (p, net) in grid.iter_mut().zip(&terminal) {
        p.sink = (-net).max(0.0);
    }
    // What is too little to push stays out, as in the general solver: added to a flow, it could tip it.
    let mut excess: Vec<f64> = terminal.iter().map(|net| if *net > EPS { f64::from(*net) } else { 0.0 }).collect();

    let mut dist = vec![FAR; grid.len()];
    distances(&grid, &mut dist, &at);
    let mut queued: Vec<bool> = excess.iter().map(|e| *e > f64::from(EPS)).collect();
    let mut now: Vec<usize> = (0..grid.len()).filter(|&i| queued[i]).collect();
    let mut next = Vec::new();
    // No path is longer than the grid has pixels.
    let too_far = u32::try_from(w * h + 1).unwrap_or(FAR);
    let (mut scanned, mut steps) = (0usize, 0usize);
    while !now.is_empty() {
        for i in now.drain(..) {
            steps += 1;
            if steps.is_multiple_of(CANCEL_EVERY) && cancel() {
                return None;
            }
            queued[i] = false;
            let mut left = excess[i];
            while left > f64::from(EPS) && dist[i] < too_far {
                let p = &mut grid[i];
                if dist[i] == 1 && p.sink > EPS {
                    let part = (left as f32).min(p.sink);
                    p.sink -= part;
                    left -= f64::from(part);
                    continue;
                }
                // Push to every neighbour one step closer; the rest say how far this pixel is then.
                let mut nearest = if p.sink > EPS { 0 } else { FAR };
                scanned += 1;
                for k in 0..8 {
                    let cap = grid[i].links[k];
                    if cap <= EPS {
                        continue;
                    }
                    let j = at(i, k);
                    if dist[j].checked_add(1) != Some(dist[i]) {
                        nearest = nearest.min(dist[j]);
                        continue;
                    }
                    let part = (left as f32).min(cap);
                    grid[i].links[k] -= part;
                    grid[j].links[k ^ 1] += part;
                    excess[j] += f64::from(part);
                    left -= f64::from(part);
                    if !queued[j] && excess[j] > f64::from(EPS) {
                        queued[j] = true;
                        next.push(j);
                    }
                    if left <= f64::from(EPS) {
                        break;
                    }
                }
                if left > f64::from(EPS) {
                    dist[i] = nearest.saturating_add(1);
                }
            }
            excess[i] = left;
        }
        if scanned > w * h / RELABEL {
            distances(&grid, &mut dist, &at);
            scanned = 0;
        }
        std::mem::swap(&mut now, &mut next);
    }
    // The excess that cannot reach the sink, and all it can still get to, is the source side.
    let mut source: Vec<bool> = excess.iter().map(|e| *e > f64::from(EPS)).collect();
    now.extend((0..grid.len()).filter(|&i| source[i]));
    while let Some(i) = now.pop() {
        for (k, &link) in grid[i].links.iter().enumerate() {
            let j = at(i, k);
            if link > EPS && !source[j] {
                source[j] = true;
                now.push(j);
            }
        }
    }
    if cancel() {
        return None;
    }
    let label = |i: usize| if free(i) { source[(i / w + 1) * stride + i % w + 1] } else { fixed[i] == HARD_FG };
    Some(Some((0..w * h).map(label).collect()))
}

/// Every pixel's distance to the sink along links with capacity left, or [`FAR`].
fn distances(grid: &[Pixel], dist: &mut [u32], at: &impl Fn(usize, usize) -> usize) {
    let mut rest = Vec::new();
    for (i, (d, p)) in dist.iter_mut().zip(grid).enumerate() {
        *d = if p.sink > EPS { 1 } else { FAR };
        if p.sink <= EPS && p.links.iter().any(|c| *c > EPS) {
            rest.push(i);
        }
    }
    // Most pixels are next to the sink: the search starts from the few that are not.
    let mut frontier: Vec<usize> = Vec::new();
    for &i in &rest {
        if (0..8).any(|k| grid[i].links[k] > EPS && dist[at(i, k)] == 1) {
            frontier.push(i);
        }
    }
    let mut far = 2;
    for &i in &frontier {
        dist[i] = far;
    }
    let mut next = Vec::new();
    while !frontier.is_empty() {
        far += 1;
        for i in frontier.drain(..) {
            for k in 0..8 {
                let j = at(i, k);
                if dist[j] == FAR && grid[j].links[k ^ 1] > EPS {
                    dist[j] = far;
                    next.push(j);
                }
            }
        }
        std::mem::swap(&mut frontier, &mut next);
    }
}

#[cfg(test)]
mod tests {
    use super::super::{FREE, HARD_BG, Rng, grid_cut_impl};
    use super::*;

    fn random_problem(rng: &mut Rng, w: usize, h: usize) -> (RgbImage, Vec<f32>, Vec<f32>, Vec<u8>) {
        let img = RgbImage::from_fn(w, h, |_, _| [rng.f32(), rng.f32(), rng.f32()]);
        // From the many small costs of Quick Selection to costs that decide most pixels alone.
        let scale = [0.004, 0.3, 4.0][(rng.next_u64() % 3) as usize];
        let cost_fg = (0..w * h).map(|_| scale * rng.f32()).collect();
        let cost_bg = (0..w * h).map(|_| if rng.next_u64().is_multiple_of(4) { scale * rng.f32() } else { 0.0 }).collect();
        let mut fixed: Vec<u8> = (0..w * h).map(|_| if rng.next_u64().is_multiple_of(23) { HARD_BG } else { FREE }).collect();
        for y in h / 3..h / 2 {
            for x in w / 3..w / 2 {
                fixed[y * w + x] = HARD_FG;
            }
        }
        (img, cost_fg, cost_bg, fixed)
    }

    #[test]
    fn the_labels_are_the_general_solvers() {
        let mut rng = Rng::new(20);
        for case in 0..120 {
            let (w, h) = (1 + (rng.next_u64() % 40) as usize, 1 + (rng.next_u64() % 40) as usize);
            let (img, cost_fg, cost_bg, fixed) = random_problem(&mut rng, w, h);
            let weight = |d2: f32| 0.02 + 1.0 / (1.0 + d2 * 9.0);
            let ours = cut(&img, &cost_fg, &cost_bg, &fixed, &weight, &|| false);
            let theirs = grid_cut_impl::<false>(&img, &cost_fg, &cost_bg, &fixed, weight, &|| false, true);
            assert_eq!(ours, Some(theirs), "case {case}: {w} x {h}");
        }
    }

    /// The labels of the solver that large grids went to before, push/relabel on the graph. It still answers when the
    /// constraints are longer than the picture, and keeps the labels past it.
    fn on_the_graph(img: &RgbImage, cost_fg: &[f32], cost_bg: &[f32], fixed: &[u8], weight: impl Fn(f32) -> f32 + Sync) -> Vec<bool> {
        let longer = [fixed, &[HARD_FG, HARD_BG]].concat();
        let mut labels = super::super::grid_cut_cancellable(img, cost_fg, cost_bg, &longer, weight, &|| false).unwrap();
        assert_eq!(labels.split_off(fixed.len()), [true, false]);
        labels
    }

    #[test]
    fn the_labels_are_those_of_push_relabel_on_the_graph() {
        let mut rng = Rng::new(21);
        for case in 0..40 {
            let (w, h) = (70 + (rng.next_u64() % 40) as usize, 70 + (rng.next_u64() % 40) as usize);
            let (img, cost_fg, cost_bg, fixed) = random_problem(&mut rng, w, h);
            let weight = |d2: f32| 0.02 + 1.0 / (1.0 + d2 * 9.0);
            let ours = cut(&img, &cost_fg, &cost_bg, &fixed, &weight, &|| false);
            assert!(ours == Some(Some(on_the_graph(&img, &cost_fg, &cost_bg, &fixed, weight))), "case {case}: {w} x {h}");
        }
    }

    /// Equal costs and equal links to both sides cancel out exactly, however large the costs.
    #[test]
    fn a_tie_is_background_as_in_the_general_solver() {
        let (w, h) = (4098, 1);
        let mut img = RgbImage::from_fn(w, h, |_, _| [0.0; 3]);
        img.px[1] = [1.0, 0.0, 0.0];
        let mut fixed = vec![FREE; w];
        (fixed[0], fixed[2]) = (HARD_FG, HARD_BG);
        let mut cost = vec![0.0; w];
        cost[1] = 512.0;
        let weight = |d2: f32| if d2 > 0.0 { 0.001 } else { 0.0 };
        let ours = cut(&img, &cost, &cost, &fixed, &weight, &|| false);
        assert_eq!(ours, Some(grid_cut_impl::<false>(&img, &cost, &cost, &fixed, weight, &|| false, true)));
        assert_eq!(ours, Some(Some(on_the_graph(&img, &cost, &cost, &fixed, weight))));
        assert!(!ours.unwrap().unwrap()[1]);
    }

    /// Costs too small to push don't add up to a flow that tips the selection.
    #[test]
    fn negligible_costs_do_not_add_up() {
        let (w, h) = (4096, 1);
        let img = RgbImage::from_fn(w, h, |x, _| [if x == 1 || x >= 3 { 1.0 } else { 0.0 }, 0.0, 0.0]);
        let (mut cost_fg, mut cost_bg) = (vec![0.0; w], vec![0.0; w]);
        cost_bg[..3].copy_from_slice(&[1.0, 6e-6, 6e-6]);
        cost_fg[3] = 1.0;
        let weight = |d2: f32| if d2 > 0.0 { 2.0 } else { 0.0 };
        let ours = cut(&img, &cost_fg, &cost_bg, &vec![FREE; w], &weight, &|| false);
        assert_eq!(ours, Some(grid_cut_impl::<false>(&img, &cost_fg, &cost_bg, &vec![FREE; w], weight, &|| false, true)));
        assert_eq!(ours, Some(Some(on_the_graph(&img, &cost_fg, &cost_bg, &vec![FREE; w], weight))));
    }

    #[test]
    fn it_stops_when_asked_while_the_grid_is_built() {
        use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
        let img = RgbImage::from_fn(64, 64, |_, _| [0.0; 3]);
        let (one, none) = (vec![1.0; 64 * 64], vec![0.0; 64 * 64]);
        let stop = AtomicBool::new(false);
        // Nothing is left to push, so only the checks around the loop can see the request.
        let weight = |_: f32| {
            stop.store(true, Relaxed);
            0.0
        };
        assert!(cut(&img, &one, &none, &[FREE; 64 * 64], &weight, &|| stop.load(Relaxed)).is_none());
    }

    #[test]
    fn it_stops_when_asked_and_leaves_other_capacities_alone() {
        let (img, cost_fg, _, mut fixed) = random_problem(&mut Rng::new(3), 90, 90);
        fixed.iter_mut().filter(|f| **f == HARD_BG).for_each(|f| *f = FREE);
        let cost_fg: Vec<f32> = cost_fg.iter().map(|_| 0.004).collect();
        let none = vec![0.0; cost_fg.len()];
        assert!(cut(&img, &cost_fg, &none, &fixed, &|_| 1.0, &|| true).is_none());
        for bad in [-1.0, f32::NAN, f32::INFINITY] {
            assert_eq!(cut(&img, &cost_fg, &none, &fixed, &move |_| bad, &|| false), Some(None), "{bad}");
        }
    }
}
