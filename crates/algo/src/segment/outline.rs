//! Select Subject's check of its own answer: does the outline follow edges of the picture?
//!
//! The colour models of [`super::subject`] know the backdrop as a set of colours, wherever they
//! lie. In a landscape, or in front of a backdrop that fades, some of it is like no part of the
//! frame and is taken for the subject, whose outline then runs across open sky or water. Here the
//! backdrop is what the frame reaches without crossing an edge instead, with geodesic distances
//! over superpixels as in "Geodesic Saliency Using Background Priors" (Y. Wei, F. Wen, W. Zhu and
//! J. Sun, ECCV 2012). Cut at several distances and each refined by a GrabCut near its outline,
//! that gives a few more subjects to choose from; the one whose outline lies on edges wins, a
//! larger one before its own parts.

use photocraft_raster::{Cancelled, Interrupt};

use super::gmm::Gmm;
use super::grabcut::{self, BG, PR_BG, PR_FG};
use super::slic::{rgb_to_lab, slic_lab};
use super::{RgbImage, components};
use crate::par;

/// Superpixels of the working copy.
const SUPERPIXELS: usize = 900;
/// Edges are scaled so that their 95th percentile is this, by at most [`GAIN`]: a pale object on a
/// pale wall has an outline too.
const STRONG: f32 = 20.0;
const GAIN: (f32, f32) = (0.5, 5.0);
/// A step up to this is free to cross: noise, and the slope of a backdrop that fades.
const FREE: f32 = 1.0;
/// Frame colours this close (CIELAB) are the same backdrop.
const SAME: f32 = 8.0;
/// The distances from the frame at which the subject is cut off.
const CUTS: [f32; 6] = [1.0, 3.0, 6.0, 12.0, 25.0, 50.0];
/// An edge counts in full from here on: an outline should lie on edges all along, not on strong
/// ones in places, which a part inside the subject often has.
const FULL: f32 = 10.0;
/// How much size counts when two subjects are compared.
const SIZE_POWER: f32 = 0.2;
/// The advantage of the subject the colour models found.
const FIRST_BONUS: f32 = 1.2;
/// The shares of the picture a subject may take.
const SIZES: (f32, f32) = (0.005, 0.9);

/// A subject with the colour models that cut it out.
pub(super) type Subject = (Vec<bool>, Gmm, Gmm);

/// The subject whose outline follows the edges of `img` clearly better than that of `first`, or
/// `None` when there is none.
pub(super) fn better(img: &RgbImage, first: &[bool], ctl: &Interrupt) -> Result<Option<Subject>, Cancelled> {
    let lab: Vec<[f32; 3]> = img.px.iter().map(|p| rgb_to_lab(*p)).collect();
    let edges = edge_map(img, &lab);
    let mut best = score(first, &edges, img.w, img.h) * FIRST_BONUS;
    let far = distance_from_frame(&lab, &edges, img.w, img.h);
    ctl.check()?;
    let found = par::map(CUTS.len(), true, |k| {
        let Some(cut) = CUTS.get(k) else { return Ok(None) };
        let core: Vec<bool> = far.iter().map(|d| d > cut).collect();
        refine(img, &core, ctl)
    });
    let mut winner = None;
    for candidate in found {
        let Some(subject) = candidate? else { continue };
        let s = score(&subject.0, &edges, img.w, img.h);
        if s > best {
            best = s;
            winner = Some(subject);
        }
    }
    Ok(winner)
}

/// Per pixel, the CIELAB step across it on a lightly smoothed copy, scaled to the picture.
fn edge_map(img: &RgbImage, lab: &[[f32; 3]]) -> Vec<f32> {
    let (w, h) = (img.w, img.h);
    let smooth = super::subject::blur_lab(&RgbImage { w, h, px: lab.to_vec() });
    let mut edges = par::map(w * h, true, |i| {
        let (x, y) = (i % w, i / w);
        let across = super::d2(smooth.at(x.saturating_sub(1), y), smooth.at((x + 2).min(w - 1), y));
        let down = super::d2(smooth.at(x, y.saturating_sub(1)), smooth.at(x, (y + 2).min(h - 1)));
        across.max(down).sqrt()
    });
    let mut sorted = edges.clone();
    sorted.sort_by(f32::total_cmp);
    let high = sorted.get(sorted.len() * 95 / 100).copied().unwrap_or(0.0);
    let gain = (STRONG / high.max(1e-3)).clamp(GAIN.0, GAIN.1);
    edges.iter_mut().for_each(|e| *e *= gain);
    edges
}

/// Per pixel, how much edge lies between it and the frame.
fn distance_from_frame(lab: &[[f32; 3]], edges: &[f32], w: usize, h: usize) -> Vec<f32> {
    let sp = slic_lab(lab, w, h, SUPERPIXELS, 10.0, 8);
    let label = |x: usize, y: usize| sp.labels.get(y * w + x).map_or(0, |l| *l as usize);
    let edge = |x: usize, y: usize| edges.get(y * w + x).copied().unwrap_or(0.0);
    // The mean edge along the border between two superpixels.
    let mut borders = std::collections::BTreeMap::<(usize, usize), (f32, f32)>::new();
    for y in 0..h {
        for x in 0..w {
            for (qx, qy) in [(x + 1, y), (x, y + 1)] {
                if qx < w && qy < h && label(x, y) != label(qx, qy) {
                    let (a, b) = (label(x, y), label(qx, qy));
                    let sum = borders.entry((a.min(b), a.max(b))).or_default();
                    sum.0 += edge(x, y).max(edge(qx, qy));
                    sum.1 += 1.0;
                }
            }
        }
    }
    let mut links = vec![Vec::new(); sp.count];
    for ((a, b), (sum, n)) in borders {
        // Superpixels that only touch at a corner are no way through.
        if n >= 3.0 {
            let cost = (sum / n - FREE).max(0.0) + 1e-3;
            for (from, to) in [(a, b), (b, a)] {
                if let Some(l) = links.get_mut(from) {
                    l.push((to, cost));
                }
            }
        }
    }
    let side = |s: usize| -> Vec<usize> {
        let mut v: Vec<usize> = match s {
            0 => (0..w).map(|x| label(x, 0)).collect(),
            1 => (0..w).map(|x| label(x, h - 1)).collect(),
            2 => (0..h).map(|y| label(0, y)).collect(),
            _ => (0..h).map(|y| label(w - 1, y)).collect(),
        };
        v.sort_unstable();
        v.dedup();
        v
    };
    let sides = [0, 1, 2, 3].map(side);
    let mut colours = vec![([0.0f32; 3], 0.0f32); sp.count];
    for (l, p) in sp.labels.iter().zip(lab) {
        if let Some((sum, n)) = colours.get_mut(*l as usize) {
            sum.iter_mut().zip(p).for_each(|(s, v)| *s += v);
            *n += 1.0;
        }
    }
    let colour = |q: usize| colours.get(q).map_or([0.0; 3], |(sum, n)| sum.map(|v| v / n.max(1.0)));
    // A subject cut off by one side of the picture is on the frame, but far from its other sides.
    // So is a shore or a ridge that the subject parts in two; that ends at the left or right, and
    // its other half, or more of its colour, is elsewhere on the frame.
    let mut seeds = Vec::new();
    for (s, own) in sides.iter().enumerate() {
        let others: Vec<usize> = sides.iter().enumerate().filter(|(o, _)| *o != s).flat_map(|(_, v)| v.iter().copied()).collect();
        let d = distances(&links, &others);
        let mut sorted = d.clone();
        sorted.sort_by(f32::total_cmp);
        let high = sorted.get(sorted.len() * 9 / 10).copied().unwrap_or(0.0);
        let elsewhere = |q: usize| others.iter().any(|o| !own.contains(o) && super::d2(colour(q), colour(*o)) < SAME * SAME);
        let near = |q: usize| high < 3.0 || d.get(q).is_some_and(|d| *d < 0.35 * high);
        let parted = |q: usize| s >= 2 && elsewhere(q);
        seeds.extend(own.iter().copied().filter(|q| near(*q) || parted(*q)));
    }
    let d = distances(&links, &seeds);
    sp.labels.iter().map(|l| d.get(*l as usize).copied().unwrap_or(0.0)).collect()
}

/// The cheapest way from any of `seeds` to every node (Dijkstra).
fn distances(links: &[Vec<(usize, f32)>], seeds: &[usize]) -> Vec<f32> {
    let mut dist = vec![f32::INFINITY; links.len()];
    let mut heap = std::collections::BinaryHeap::new();
    for s in seeds {
        if let Some(d) = dist.get_mut(*s) {
            *d = 0.0;
            heap.push(super::subject::Item(0.0, *s));
        }
    }
    while let Some(super::subject::Item(d, u)) = heap.pop() {
        if dist.get(u).is_none_or(|best| d > *best) {
            continue;
        }
        for (v, cost) in links.get(u).into_iter().flatten() {
            if let Some(best) = dist.get_mut(*v)
                && d + cost < *best
            {
                *best = d + cost;
                heap.push(super::subject::Item(d + cost, *v));
            }
        }
    }
    dist
}

/// `core` cut out by colour within a narrow band around it, or `None` when that leaves nothing.
fn refine(img: &RgbImage, core: &[bool], ctl: &Interrupt) -> Result<Option<Subject>, Cancelled> {
    let (w, h) = (img.w, img.h);
    let core = solid(&large_parts(core, w, h), w, h);
    let band = (w.min(h) * 3 / 100).max(3);
    let near = dilate(&core, w, h, band);
    let mut trimap: Vec<u8> = core
        .iter()
        .zip(&near)
        .map(|(c, n)| {
            if *c {
                PR_FG
            } else if *n {
                PR_BG
            } else {
                BG
            }
        })
        .collect();
    if !trimap.contains(&PR_FG) || !trimap.contains(&BG) {
        return Ok(None);
    }
    let Some((fg, bg)) = grabcut::grabcut_with(img, &mut trimap, 3, ctl)? else { return Ok(None) };
    let cut: Vec<bool> = trimap.iter().map(|t| *t == PR_FG || *t == grabcut::FG).collect();
    let mask = large_parts(&cut, w, h);
    Ok(mask.contains(&true).then_some((mask, fg, bg)))
}

/// The connected parts of `mask` at least a fifth the size of the largest.
fn large_parts(mask: &[bool], w: usize, h: usize) -> Vec<bool> {
    let (labels, sizes) = components(mask, w, h);
    let largest = sizes.iter().skip(1).copied().max().unwrap_or(0);
    labels.iter().map(|l| *l != 0 && sizes.get(*l as usize).is_some_and(|n| n * 5 >= largest)).collect()
}

/// `mask` with its holes filled.
fn solid(mask: &[bool], w: usize, h: usize) -> Vec<bool> {
    let open: Vec<bool> = mask.iter().map(|m| !m).collect();
    let frame: Vec<bool> = (0..w * h).map(|i| i < w || i + w >= w * h || i % w == 0 || i % w == w - 1).collect();
    super::keep_seeded(&open, &frame, w, h).iter().map(|outside| !outside).collect()
}

/// `mask` grown by `r` pixels in a square.
fn dilate(mask: &[bool], w: usize, h: usize, r: usize) -> Vec<bool> {
    let rows = par::map(w * h, true, |i| {
        let (x, start) = (i % w, i - i % w);
        mask.get(start + x.saturating_sub(r)..start + (x + r + 1).min(w)).is_some_and(|row| row.contains(&true))
    });
    par::map(w * h, true, |i| {
        let (x, y) = (i % w, i / w);
        (y.saturating_sub(r)..(y + r + 1).min(h)).any(|q| rows.get(q * w + x) == Some(&true))
    })
}

/// How well the outline of `mask` follows `edges`, from 0 to [`FULL`], with some weight for its
/// size. Where the mask meets the frame there is no edge to follow: that counts against it, though
/// less on the side it meets most, where the picture may cut the subject off.
fn score(mask: &[bool], edges: &[f32], w: usize, h: usize) -> f32 {
    let on = |i: usize| mask.get(i) == Some(&true);
    let edge = |i: usize| edges.get(i).copied().unwrap_or(0.0);
    let (mut area, mut sum, mut length) = (0.0f32, 0.0f32, 0.0f32);
    let mut contact = [0.0f32; 4];
    for i in 0..w * h {
        let (x, y) = (i % w, i / w);
        for (inside, q) in [(x + 1 < w, i + 1), (y + 1 < h, i + w)] {
            if inside && on(i) != on(q) {
                sum += edge(i).max(edge(q)).min(FULL);
                length += 1.0;
            }
        }
        if on(i) {
            area += 1.0;
            for (c, at) in contact.iter_mut().zip([y == 0, y + 1 == h, x == 0, x + 1 == w]) {
                *c += f32::from(u8::from(at));
            }
        }
    }
    let share = area / (w * h).max(1) as f32;
    if share < SIZES.0 || share > SIZES.1 {
        return 0.0;
    }
    let most = contact.iter().copied().fold(0.0, f32::max);
    let others = contact.iter().sum::<f32>() - most;
    sum / (length + others + 0.5 * most).max(1.0) * share.powf(SIZE_POWER)
}

#[cfg(test)]
mod tests {
    use photocraft_geom::Rect;

    use super::super::subject::select_subject;
    use super::super::{ImageSampler, RgbImage};
    use super::*;

    const W: usize = 300;
    const H: usize = 200;

    /// A sky that glows around a low sun, a ridge and a lake.
    fn landscape(x: usize, y: usize) -> [f32; 3] {
        let (fx, fy) = (x as f32 / W as f32, y as f32 / H as f32);
        let glow = (-((fx - 0.7).powi(2) + (fy - 0.5).powi(2)) / 0.03).exp();
        if fy < 0.5 - 0.1 * (fx * 5.0).sin().abs() {
            [0.45 + 0.5 * glow, 0.65 + 0.3 * glow, 0.8 + 0.15 * glow]
        } else if fy < 0.6 {
            [0.35, 0.4, 0.3]
        } else {
            [0.1 + 0.2 * (1.0 - fy), 0.4, 0.45]
        }
    }

    /// The share of `truth` and the selection that both hold.
    fn overlap(img: &RgbImage, truth: impl Fn(usize, usize) -> bool) -> f32 {
        let canvas = Rect::new(0, 0, W as i32, H as i32);
        let found = select_subject(&ImageSampler { img, origin: (0, 0) }, canvas);
        let (mut both, mut any) = (0.0f32, 0.0f32);
        for i in 0..W * H {
            let on = found.as_ref().is_some_and(|r| r.at((i % W) as i32, (i / W) as i32) > 0.5);
            let t = truth(i % W, i / W);
            both += f32::from(u8::from(on && t));
            any += f32::from(u8::from(on || t));
        }
        both / any.max(1.0)
    }

    #[test]
    fn a_subject_in_a_landscape_leaves_the_landscape_out() {
        let ball = |x: usize, y: usize| x.abs_diff(110).pow(2) + y.abs_diff(110).pow(2) < 45 * 45;
        let figure = |x: usize, y: usize| x.abs_diff(110) < 35 && y > 60;
        for (name, truth) in [("ball", &ball as &dyn Fn(usize, usize) -> bool), ("figure cut off by the bottom edge", &figure)] {
            let img = RgbImage::from_fn(W, H, |x, y| if truth(x, y) { [0.75, 0.2, 0.1] } else { landscape(x, y) });
            let share = overlap(&img, truth);
            assert!(share > 0.9, "{name}: {share}");
        }
    }

    #[test]
    fn an_outline_on_edges_beats_one_across_a_fading_backdrop_and_one_inside() {
        let img = RgbImage::from_fn(W, H, |x, y| {
            let v = 0.3 + 0.3 * (y as f32 / H as f32);
            match x.abs_diff(150).max(y.abs_diff(100)) {
                0..20 => [0.9, 0.3, 0.1],
                20..50 => [0.8, 0.8, 0.2],
                _ => [v, v, v],
            }
        });
        let lab: Vec<[f32; 3]> = img.px.iter().map(|p| rgb_to_lab(*p)).collect();
        let edges = edge_map(&img, &lab);
        let square = |r: usize| (0..W * H).map(|i| (i % W).abs_diff(150).max((i / W).abs_diff(100)) < r).collect::<Vec<bool>>();
        let [inside, whole, halo] = [20, 50, 75].map(|r| score(&square(r), &edges, W, H));
        assert!(whole > inside && whole > halo, "inside {inside}, whole {whole}, halo {halo}");
    }

    #[test]
    fn tiny_and_flat_pictures_have_no_better_outline() {
        for (w, h) in [(1, 1), (2, 9), (4, 4), (40, 3), (30, 30)] {
            let img = RgbImage::from_fn(w, h, |_, _| [0.5, 0.5, 0.5]);
            assert!(better(&img, &vec![false; w * h], &Interrupt::NONE).unwrap().is_none(), "{w} x {h}");
        }
    }
}
