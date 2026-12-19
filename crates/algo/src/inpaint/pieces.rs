//! Completion by whole pieces: every hole pixel copies the pixel at one of a few displacements,
//! chosen so that neighbouring pieces, and the pieces and the hole's surroundings, agree where
//! they meet.
//!
//! The scheme is the shift-map of Y. Pritch, E. Kav-Venaki, S. Peleg, *Shift-Map Image Editing*,
//! ICCV 2009, with the displacements of K. He, J. Sun, *Statistics of Patch Offsets for Image
//! Completion*, ECCV 2012: photographs repeat themselves at a few dominant displacements (along a
//! shore, a skyline, courses of brick), which are the peaks of the histogram of the displacements
//! between similar patches. Here those peaks are joined by the displacements that best continue
//! the image at the hole's edge. The labelling is optimised by alpha-expansion (Y. Boykov,
//! O. Veksler, R. Zabih, PAMI 2001) on a small copy and refined up the pyramid.
//!
//! Unlike the patch votes of [`super::complete`] nothing is ever averaged, so grain and fine
//! texture survive whatever the hole's size. With colour adaptation the steps of tone left
//! between pieces are spread over them (a Poisson solve), each step within the adaptation's bias.

use photocraft_raster::{Cancelled, Interrupt};

use super::common::{Bounds, Level, Px, Rng};
use super::sources::{Sources, downsample, hole_bounds, valid_sources};
use super::{Adapt, Cow, par};
use crate::segment::maxflow::Graph;

type Shift = (i32, i32);

/// Hole pixels the first labelling may have: the pyramid goes down until it has no more.
const MAX_FIRST_PIXELS: usize = 10_000;
/// Above this many hole pixels a finer level only moves the seams, not whole pieces.
const MAX_FREE_PIXELS: usize = 24_000;
/// Half the side of the patches compared to find displacements.
const PATCH: i32 = 3;
/// Displacements kept from the image's own repetition and from the hole's edge.
const REPEATED: usize = 40;
const CONTINUING: usize = 24;
/// How far from the hole's edge the known image must agree with what a piece would continue.
const CONTEXT: i32 = 3;
/// What a comparison with a pixel that is no source costs (no two colours differ by more).
const MISSING: f32 = 2.0;
/// The cost of a pixel whose displacement leads to no source.
const NO_SOURCE: f32 = 1.0e4;
const NONE: u32 = u32::MAX;

const NEIGHBOURS: [(i32, i32); 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];

/// A level of the pyramid and the hole's bounds in it.
struct View<'a> {
    w: usize,
    h: usize,
    ch: usize,
    img: &'a [f32],
    px: &'a [Px],
    hb: Bounds,
}

impl View<'_> {
    fn role(&self, x: i32, y: i32) -> Px {
        if x < 0 || y < 0 || x as usize >= self.w || y as usize >= self.h {
            return Px::Void;
        }
        self.px.get(y as usize * self.w + x as usize).copied().unwrap_or(Px::Void)
    }

    fn colour(&self, x: i32, y: i32) -> Option<&[f32]> {
        if x < 0 || y < 0 || x as usize >= self.w {
            return None;
        }
        let i = (y as usize * self.w + x as usize) * self.ch;
        self.img.get(i..i + self.ch)
    }

    /// The pixel that displacement `s` copies to `(x, y)`.
    fn copied(&self, x: i32, y: i32, s: Shift) -> Option<&[f32]> {
        let (sx, sy) = (x + s.0, y + s.1);
        if self.role(sx, sy) == Px::Source { self.colour(sx, sy) } else { None }
    }

    /// The known pixel at `(x, y)`.
    fn known(&self, x: i32, y: i32) -> Option<&[f32]> {
        if matches!(self.role(x, y), Px::Known | Px::Source) { self.colour(x, y) } else { None }
    }

    /// What the seam between displacements `a` and `b` shows at `(x, y)`.
    fn step(&self, x: i32, y: i32, a: Shift, b: Shift) -> f32 {
        if a == b {
            return 0.0;
        }
        match (self.copied(x, y, a), self.copied(x, y, b)) {
            (Some(p), Some(q)) => distance(p, q),
            (None, None) => 0.0,
            _ => MISSING,
        }
    }

    /// The seam between neighbouring pixels of displacements `a` and `b`.
    fn seam(&self, p: (i32, i32), q: (i32, i32), a: Shift, b: Shift) -> f32 {
        self.step(p.0, p.1, a, b) + self.step(q.0, q.1, a, b)
    }

    /// What copying displacement `s` to the hole pixel `(x, y)` costs on its own: nothing inside,
    /// near the edge the mismatch with the known image around it (so that lines crossing the edge
    /// go on, which the touching pixels alone do not tell).
    fn edge(&self, x: i32, y: i32, s: Shift) -> f32 {
        if self.copied(x, y, s).is_none() {
            return NO_SOURCE;
        }
        let mut cost = 0.0;
        for dy in -CONTEXT..=CONTEXT {
            for dx in -CONTEXT..=CONTEXT {
                let (qx, qy) = (x + dx, y + dy);
                if let Some(q) = self.known(qx, qy) {
                    let d2 = dx * dx + dy * dy;
                    // A touching pixel also stands for its side of the seam, the step on the
                    // hole's side having nothing to be compared with.
                    let weight = 0.5 / d2 as f32 + if d2 == 1 { 2.0 } else { 0.0 };
                    cost += weight * self.copied(qx, qy, s).map_or(MISSING / 4.0, |c| distance(c, q));
                }
            }
        }
        cost
    }
}

/// How visible a step from `a` to `b` is: between the Euclidean distance, under which one broken
/// line costs no more than a faint seam many times as long, and its square, which all but ignores
/// faint seams.
fn distance(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| (x - y) * (x - y)).sum::<f32>().powf(0.75)
}

/// The displacement of every pixel of the hole's bounds, as an index into `shifts`
/// ([`NONE`] outside the hole).
struct Labels {
    shifts: Vec<Shift>,
    at: Vec<u32>,
}

impl Labels {
    fn shift(&self, label: u32) -> Shift {
        self.shifts.get(label as usize).copied().unwrap_or((0, 0))
    }
}

/// Fills the hole of `img` with copied pieces. `None` when no patch can be copied, or when some
/// hole pixel has no source at any displacement tried.
#[allow(clippy::too_many_arguments)]
pub(crate) fn complete_pieces(
    w: usize,
    h: usize,
    ch: usize,
    img: &[f32],
    px: &[Px],
    adapt: Adapt,
    unadapted: Option<usize>,
    seed: u64,
    ctl: &Interrupt,
) -> Result<Option<Vec<f32>>, Cancelled> {
    if ch == 0 || w.checked_mul(h) != Some(px.len()) || px.len().checked_mul(ch) != Some(img.len()) {
        return Ok(None);
    }
    let Some(hb) = hole_bounds(w, h, px) else { return Ok(Some(img.to_vec())) };
    let mut levels = vec![(Level { w, h, img: Cow::Borrowed(img), px: Cow::Borrowed(px) }, hb)];
    while let Some((l, b)) = levels.last() {
        ctl.check()?;
        let holes = l.px.iter().filter(|p| **p == Px::Hole).count();
        let least = 8 * PATCH as usize;
        if holes <= MAX_FIRST_PIXELS || l.w / 2 < least || l.h / 2 < least {
            break;
        }
        let next = (downsample(l, ch), b.half());
        levels.push(next);
    }
    let mut labels: Option<Labels> = None;
    for (done, (l, hb)) in levels.iter().rev().enumerate() {
        ctl.check()?;
        let v = View { w: l.w, h: l.h, ch, img: &l.img, px: &l.px, hb: *hb };
        labels = match labels {
            None => first_labels(&v, seed, ctl)?,
            Some(coarse) => Some(refine(&v, &coarse, ctl)?),
        };
        if labels.is_none() {
            return Ok(None);
        }
        ctl.progress((done + 1) as f32 / (levels.len() + 1) as f32);
    }
    let (Some(labels), Some((l, hb))) = (labels, levels.first()) else { return Ok(None) };
    let v = View { w, h, ch, img: &l.img, px: &l.px, hb: *hb };
    render(&v, &labels, adapt, unadapted, ctl)
}

/// The labelling of the coarsest level.
fn first_labels(v: &View, seed: u64, ctl: &Interrupt) -> Result<Option<Labels>, Cancelled> {
    let r = PATCH as usize;
    let valid = valid_sources(v.w, v.h, r, v.px, ctl).ok_or(Cancelled)?;
    let sources = Sources::new(&valid, v.w);
    if sources.len() == 0 {
        return Ok(None);
    }
    let all = sources.all(&valid, v.w);
    let mut shifts = continuing_shifts(v, &all, ctl)?;
    for s in repeated_shifts(v, &valid, &all, seed, ctl)? {
        if !shifts.contains(&s) {
            shifts.push(s);
        }
    }
    cover(v, &mut shifts);
    // Start each pixel at the displacement that suits it best on its own.
    let at = par::map(v.hb.area(), true, |k| {
        let (x, y) = cell(v.hb, k);
        if v.role(x, y) != Px::Hole {
            return NONE;
        }
        let costs = shifts.iter().map(|s| v.edge(x, y, *s));
        costs.enumerate().min_by(|a, b| a.1.total_cmp(&b.1)).map_or(0, |(i, _)| i as u32)
    });
    let mut labels = Labels { shifts, at };
    let everywhere = vec![true; v.hb.area()];
    for _ in 0..4 {
        let mut changed = false;
        for alpha in 0..labels.shifts.len() {
            ctl.check()?;
            changed |= expand(v, &mut labels, alpha as u32, &everywhere, ctl)?;
        }
        if !changed {
            break;
        }
    }
    Ok(Some(labels))
}

fn cell(hb: Bounds, k: usize) -> (i32, i32) {
    let bw = hb.width().max(1);
    ((hb.x0 + k % bw) as i32, (hb.y0 + k / bw) as i32)
}

/// One alpha-expansion move over the pixels marked in `free`: the best labelling in which any of
/// them may change to `alpha`. Whether anything changed.
fn expand(v: &View, labels: &mut Labels, alpha: u32, free: &[bool], ctl: &Interrupt) -> Result<bool, Cancelled> {
    let (bw, sa) = (v.hb.width(), labels.shift(alpha));
    let mut node = vec![NONE; labels.at.len()];
    let mut cells = Vec::new();
    for (k, (l, f)) in labels.at.iter().zip(free).enumerate() {
        let (x, y) = cell(v.hb, k);
        if *f && *l != NONE && *l != alpha && v.copied(x, y, sa).is_some() {
            if let Some(n) = node.get_mut(k) {
                *n = cells.len() as u32;
            }
            cells.push(k);
        }
    }
    if cells.is_empty() {
        return Ok(false);
    }
    // Per node: what keeping its label costs less what changing it does.
    let mut unary = vec![0.0f32; cells.len()];
    let mut g = Graph::with_capacity(cells.len(), cells.len() * 2);
    for (n, &k) in cells.iter().enumerate() {
        let p = cell(v.hb, k);
        let sp = labels.shift(labels.at.get(k).copied().unwrap_or(NONE));
        let mut keep = v.edge(p.0, p.1, sp) - v.edge(p.0, p.1, sa);
        for (i, (dx, dy)) in NEIGHBOURS.into_iter().enumerate() {
            let q = (p.0 + dx, p.1 + dy);
            if v.role(q.0, q.1) != Px::Hole {
                continue;
            }
            let kq = (q.1 as usize - v.hb.y0) * bw + (q.0 as usize - v.hb.x0);
            let sq = labels.shift(labels.at.get(kq).copied().unwrap_or(NONE));
            let both = v.seam(p, q, sp, sq);
            let only_p = v.seam(p, q, sa, sq);
            match node.get(kq).copied().unwrap_or(NONE) {
                // A neighbour that stays as it is.
                NONE => keep += both - only_p,
                // Each pair once. With E(p changes, q changes): E(0,0) = both, E(1,0) = only_p,
                // E(0,1) = only_q and E(1,1) = 0.
                m if i < 2 => {
                    let only_q = v.seam(p, q, sp, sa);
                    keep += both - only_p;
                    if let Some(u) = unary.get_mut(m as usize) {
                        *u += only_p;
                    }
                    g.add_edge(n, m as usize, (only_q + only_p - both).max(0.0), 0.0);
                }
                _ => {}
            }
        }
        if let Some(u) = unary.get_mut(n) {
            *u += keep;
        }
    }
    for (n, u) in unary.iter().enumerate() {
        g.add_tweights(n, (-u).max(0.0), u.max(0.0));
    }
    let cancel = || ctl.cancelled();
    g.maxflow_bk_with(&cancel).ok_or(Cancelled)?;
    let mut changed = false;
    for (n, &k) in cells.iter().enumerate() {
        if !g.in_source(n)
            && let Some(l) = labels.at.get_mut(k)
        {
            *l = alpha;
            changed = true;
        }
    }
    Ok(changed)
}

/// The labelling of a finer level from the next coarser one: the same pieces at twice the
/// displacement, which may then shift by a pixel and trade pixels along their seams.
fn refine(v: &View, coarse: &Labels, ctl: &Interrupt) -> Result<Labels, Cancelled> {
    const MOVES: [Shift; 9] = [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, -1), (1, -1), (-1, 1)];
    let chb = v.hb.half();
    let (bw, bh, cw) = (v.hb.width(), v.hb.height(), chb.width());
    let mut used = vec![false; coarse.shifts.len()];
    for l in &coarse.at {
        if let Some(u) = used.get_mut(*l as usize) {
            *u = true;
        }
    }
    let shifts = coarse.shifts.iter().flat_map(|s| MOVES.map(|m| (2 * s.0 + m.0, 2 * s.1 + m.1))).collect();
    let at: Vec<u32> = (0..v.hb.area())
        .map(|k| {
            let (x, y) = cell(v.hb, k);
            if v.role(x, y) != Px::Hole {
                return NONE;
            }
            let ck = (y as usize / 2 - chb.y0) * cw + (x as usize / 2 - chb.x0);
            coarse.at.get(ck).map_or(0, |l| if *l == NONE { 0 } else { l * MOVES.len() as u32 })
        })
        .collect();
    let mut labels = Labels { shifts, at };
    let holes = labels.at.iter().filter(|l| **l != NONE).count();
    let band = if holes > MAX_FREE_PIXELS {
        // Where pieces meet each other or the hole's edge.
        let seams: Vec<bool> = (0..labels.at.len())
            .map(|k| {
                let l = labels.at.get(k).copied().unwrap_or(NONE);
                let (x, y) = (k % bw, k / bw);
                let differs = |nx: usize, ny: usize| nx >= bw || ny >= bh || labels.at.get(ny * bw + nx) != Some(&l);
                l != NONE && (differs(x + 1, y) || differs(x, y + 1) || differs(x.wrapping_sub(1), y) || differs(x, y.wrapping_sub(1)))
            })
            .collect();
        grow(&seams, bw, bh, 3)
    } else {
        vec![true; labels.at.len()]
    };
    for (c, _) in used.iter().enumerate().filter(|(_, u)| **u) {
        let base = (c * MOVES.len()) as u32;
        // The piece and a margin it may grow into.
        let piece: Vec<bool> = labels.at.iter().map(|l| *l != NONE && *l / MOVES.len() as u32 == c as u32).collect();
        let free: Vec<bool> = grow(&piece, bw, bh, 4).iter().zip(&band).map(|(a, b)| *a && *b).collect();
        for m in 0..MOVES.len() as u32 {
            ctl.check()?;
            expand(v, &mut labels, base + m, &free, ctl)?;
        }
    }
    Ok(labels)
}

/// `m` grown by `r` cells in each direction (a square).
fn grow(m: &[bool], w: usize, h: usize, r: usize) -> Vec<bool> {
    let s = super::sources::integral(w, h, m);
    let r = r as i32;
    (0..m.len())
        .map(|k| {
            let (x, y) = ((k % w.max(1)) as i32, (k / w.max(1)) as i32);
            super::sources::window_count(&s, w, h, x - r, y - r, x + r + 1, y + r + 1) > 0
        })
        .collect()
}

/// The displacements at which the image repeats: the peaks of the histogram of the displacement
/// from each patch to the one most like it elsewhere (He & Sun).
fn repeated_shifts(v: &View, valid: &[bool], all: &[(i32, i32)], seed: u64, ctl: &Interrupt) -> Result<Vec<Shift>, Cancelled> {
    let (w, h) = (v.w as i32, v.h as i32);
    let far = (v.w.max(v.h) / 15).max(PATCH as usize + 1) as i32;
    let allowed = |p: (i32, i32), q: (i32, i32)| {
        let ok = q.0 >= 0 && q.1 >= 0 && q.0 < w && q.1 < h && valid.get((q.1 * w + q.0) as usize) == Some(&true);
        ok && ((p.0 - q.0).abs() >= far || (p.1 - q.1).abs() >= far)
    };
    let cost = |p: (i32, i32), q: (i32, i32), limit: f32| {
        let mut sum = 0.0f32;
        let span = (2 * PATCH + 1) as usize * v.ch;
        for dy in -PATCH..=PATCH {
            let at = |c: (i32, i32)| ((c.1 + dy) * w + c.0 - PATCH) as usize * v.ch;
            if let (Some(a), Some(b)) = (v.img.get(at(p)..at(p) + span), v.img.get(at(q)..at(q) + span)) {
                sum += a.iter().zip(b).map(|(x, y)| (x - y) * (x - y)).sum::<f32>();
            }
            if sum >= limit {
                return f32::INFINITY;
            }
        }
        sum
    };
    let attempt = |p: (i32, i32), q: (i32, i32), best: &mut (i32, i32), bc: &mut f32| {
        if allowed(p, q) {
            let c = cost(p, q, *bc);
            if c < *bc {
                (*best, *bc) = (q, c);
            }
        }
    };
    // PatchMatch, in bands of rows so that the result does not depend on the threads.
    const BAND: usize = 16;
    let mut field = vec![((0i32, 0i32), f32::INFINITY); v.w * v.h];
    par::chunks_mut(&mut field, BAND * v.w, true, |band, out| {
        let mut rng = Rng::new(seed ^ (band as u64).wrapping_mul(0x2545_F491_4F6C_DD1D));
        for pass in 0..5 {
            if ctl.cancelled() {
                return;
            }
            for i in 0..out.len() {
                let i = if pass % 2 == 0 { i } else { out.len() - 1 - i };
                let p = ((i % v.w) as i32, (band * BAND + i / v.w) as i32);
                if valid.get((p.1 * w + p.0) as usize) != Some(&true) {
                    continue;
                }
                let Some(&(mut best, mut bc)) = out.get(i) else { continue };
                if pass == 0 {
                    for _ in 0..6 {
                        if let Some(q) = all.get(rng.range(0, all.len() as i32 - 1) as usize) {
                            attempt(p, *q, &mut best, &mut bc);
                        }
                    }
                }
                let step = if pass % 2 == 0 { 1 } else { -1 };
                for (dx, dy) in [(step, 0), (0, step)] {
                    let n = i as i64 - i64::from(dx) - i64::from(dy) * v.w as i64;
                    if let Some(&(m, c)) = usize::try_from(n).ok().and_then(|n| out.get(n))
                        && c.is_finite()
                    {
                        attempt(p, (m.0 + dx, m.1 + dy), &mut best, &mut bc);
                    }
                }
                let mut rad = w.max(h);
                while rad >= 1 {
                    let q = (best.0 + rng.range(-rad, rad), best.1 + rng.range(-rad, rad));
                    attempt(p, q, &mut best, &mut bc);
                    rad /= 3;
                }
                if let Some(o) = out.get_mut(i) {
                    *o = (best, bc);
                }
            }
        }
    });
    ctl.check()?;
    // A displacement serves in both directions: the hole may lie on either side.
    let (gw, gh) = (2 * v.w + 1, 2 * v.h + 1);
    let mut votes = vec![0.0f32; gw * gh];
    for (i, (q, c)) in field.iter().enumerate() {
        if c.is_finite() {
            let s = (q.0 - (i % v.w) as i32, q.1 - (i / v.w) as i32);
            for s in [s, (-s.0, -s.1)] {
                if let Some(n) = votes.get_mut(((s.1 + h) as usize) * gw + (s.0 + w) as usize) {
                    *n += 1.0;
                }
            }
        }
    }
    let votes = crate::matting::gaussian_blur(&votes, gw, gh, 1.4);
    let mut order: Vec<usize> = (0..votes.len()).filter(|i| votes.get(*i).is_some_and(|n| *n > 1e-3)).collect();
    let of = |i: &usize| votes.get(*i).copied().unwrap_or(0.0);
    order.sort_by(|a, b| of(b).total_cmp(&of(a)).then(a.cmp(b)));
    let mut out: Vec<Shift> = Vec::new();
    for i in order {
        if out.len() >= REPEATED {
            break;
        }
        let s = ((i % gw) as i32 - w, (i / gw) as i32 - h);
        // One label per peak.
        if out.iter().all(|o| (o.0 - s.0).abs() > 3 || (o.1 - s.1).abs() > 3) && serves(v, s) {
            out.push(s);
        }
    }
    Ok(out)
}

/// Whether displacement `s` gives any hole pixel a source (tried on a sparse grid).
fn serves(v: &View, s: Shift) -> bool {
    let (nx, ny) = ((v.hb.width() / 12).max(1), (v.hb.height() / 12).max(1));
    (v.hb.y0..v.hb.y1)
        .step_by(ny)
        .any(|y| (v.hb.x0..v.hb.x1).step_by(nx).any(|x| v.role(x as i32, y as i32) == Px::Hole && v.copied(x as i32, y as i32, s).is_some()))
}

/// The displacements that best continue the image into the hole: for patches along its edge, the
/// source patch most like their known part.
fn continuing_shifts(v: &View, all: &[(i32, i32)], ctl: &Interrupt) -> Result<Vec<Shift>, Cancelled> {
    let mut rim: Vec<(i32, i32)> = Vec::new();
    for k in 0..v.hb.area() {
        let (x, y) = cell(v.hb, k);
        if v.role(x, y) == Px::Hole && NEIGHBOURS.iter().any(|(dx, dy)| v.known(x + dx, y + dy).is_some()) {
            rim.push((x, y));
        }
    }
    // Enough of them to see every part of the edge, few enough to compare with every source.
    let budget = (60_000_000 / all.len().max(1)).clamp(40, 600);
    let stride = rim.len().div_ceil(budget).max(1);
    let centres: Vec<(i32, i32)> = rim.into_iter().step_by(stride).collect();
    let r = PATCH + 1;
    let found = par::map(centres.len(), true, |i| {
        let &(x, y) = centres.get(i)?;
        if ctl.cancelled() {
            return None;
        }
        let known: Vec<(Shift, &[f32])> =
            (-r..=r).flat_map(|dy| (-r..=r).map(move |dx| (dx, dy))).filter_map(|d| v.known(x + d.0, y + d.1).map(|c| (d, c))).collect();
        let mut best = (f32::INFINITY, (0, 0));
        for &(sx, sy) in all {
            let mut sum = 0.0;
            for (d, c) in &known {
                // Off the sources the comparison is neither for nor against.
                sum += v.copied(sx + d.0, sy + d.1, (0, 0)).map_or(0.02, |s| c.iter().zip(s).map(|(a, b)| (a - b) * (a - b)).sum::<f32>());
                if sum >= best.0 {
                    break;
                }
            }
            if sum < best.0 {
                best = (sum, (sx - x, sy - y));
            }
        }
        Some(best.1)
    });
    ctl.check()?;
    let mut tally: Vec<(Shift, f32)> = Vec::new();
    for s in found.into_iter().flatten() {
        match tally.iter_mut().find(|(o, _)| (o.0 - s.0).abs() <= 1 && (o.1 - s.1).abs() <= 1) {
            Some((_, n)) => *n += 1.0,
            None => tally.push((s, 1.0)),
        }
    }
    tally.sort_by(|a, b| b.1.total_cmp(&a.1));
    Ok(tally.into_iter().take(CONTINUING).map(|(s, _)| s).collect())
}

/// Adds displacements until every hole pixel has a source at one of them, if it can be done.
fn cover(v: &View, shifts: &mut Vec<Shift>) {
    let reach = v.w.max(v.h) as i32;
    for k in 0..v.hb.area() {
        let (x, y) = cell(v.hb, k);
        if v.role(x, y) != Px::Hole || shifts.iter().any(|s| v.copied(x, y, *s).is_some()) {
            continue;
        }
        let nearest = (1..reach)
            .flat_map(|d| [(d, 0), (-d, 0), (0, d), (0, -d), (d, d), (-d, -d), (d, -d), (-d, d)])
            .find(|s| v.copied(x + 2 * s.0.signum(), y + 2 * s.1.signum(), *s).is_some() && v.copied(x, y, *s).is_some());
        shifts.extend(nearest);
    }
}

/// The filled image: each hole pixel's copy, its tone adapted.
fn render(v: &View, labels: &Labels, adapt: Adapt, unadapted: Option<usize>, ctl: &Interrupt) -> Result<Option<Vec<f32>>, Cancelled> {
    let mut out = v.img.to_vec();
    for (k, l) in labels.at.iter().enumerate() {
        if *l == NONE {
            continue;
        }
        let (x, y) = cell(v.hb, k);
        let i = (y as usize * v.w + x as usize) * v.ch;
        match (v.copied(x, y, labels.shift(*l)), out.get_mut(i..i + v.ch)) {
            (Some(s), Some(d)) => d.copy_from_slice(s),
            _ => return Ok(None),
        }
    }
    if adapt.is_none() {
        return Ok(Some(out));
    }
    let tones = tone(v, labels, adapt.bias, ctl)?;
    for (c, t) in tones.iter().enumerate().filter(|(c, _)| Some(*c) != unadapted) {
        for (k, l) in labels.at.iter().enumerate() {
            if *l != NONE {
                let (x, y) = cell(v.hb, k);
                let i = (y as usize * v.w + x as usize) * v.ch + c;
                if let (Some(o), Some(t)) = (out.get_mut(i), t.get(k)) {
                    *o += t;
                }
            }
        }
    }
    Ok(Some(out))
}

/// Per channel and cell of the hole's bounds, what to add so that the pieces' tones meet.
fn tone(v: &View, labels: &Labels, limit: f32, ctl: &Interrupt) -> Result<Vec<Vec<f32>>, Cancelled> {
    const REACH: i32 = 3;
    let (bw, bh) = (v.hb.width(), v.hb.height());
    // The bounds and a frame of one known cell around them.
    let (gw, gh) = (bw + 2, bh + 2);
    let label = |gx: i32, gy: i32| {
        if gx < 1 || gy < 1 || gx as usize > bw || gy as usize > bh {
            return NONE;
        }
        labels.at.get((gy as usize - 1) * bw + gx as usize - 1).copied().unwrap_or(NONE)
    };
    let place = |g: usize| ((g % gw) as i32 - 1 + v.hb.x0 as i32, (g / gw) as i32 - 1 + v.hb.y0 as i32);
    // The mean of `a − b` near (x, y), where `None` is the known image.
    let differ = |x: i32, y: i32, a: Option<Shift>, b: Option<Shift>| {
        let mut sum = vec![0.0f32; v.ch];
        let mut n = 0.0f32;
        for dy in -REACH..=REACH {
            for dx in -REACH..=REACH {
                let (zx, zy) = (x + dx, y + dy);
                let of = |s: Option<Shift>| match s {
                    Some(s) => v.copied(zx, zy, s),
                    None => v.known(zx, zy),
                };
                if let (Some(p), Some(q)) = (of(a), of(b)) {
                    n += 1.0;
                    sum.iter_mut().zip(p.iter().zip(q)).for_each(|(o, (p, q))| *o += p - q);
                }
            }
        }
        // A step beyond the limit is a real edge rather than a change of tone: the bigger it is,
        // the less of it is corrected.
        sum.iter().map(|s| if n == 0.0 { 0.0 } else { s / n }).map(|m| if m.abs() <= limit { m } else { limit * limit / m }).collect::<Vec<f32>>()
    };
    let steps = par::map(gw * gh, true, |g| {
        let ((gx, gy), (x, y)) = (((g % gw) as i32, (g / gw) as i32), place(g));
        let here = label(gx, gy);
        [(1, 0), (0, 1)].map(|(dx, dy)| {
            let there = label(gx + dx, gy + dy);
            if here == there || (there == NONE && v.known(x + dx, y + dy).is_none()) || (here == NONE && v.known(x, y).is_none()) {
                return Vec::new();
            }
            let shift = |l: u32| (l != NONE).then(|| labels.shift(l));
            differ(x, y, shift(here), shift(there))
        })
    });
    ctl.check()?;
    let roles: Vec<Cell> = (0..gw * gh)
        .map(|g| {
            let (x, y) = place(g);
            if label((g % gw) as i32, (g / gw) as i32) != NONE {
                Cell::Free
            } else if v.known(x, y).is_some() {
                Cell::Fixed
            } else {
                Cell::Absent
            }
        })
        .collect();
    let planes = par::map(v.ch, true, |c| {
        let part = |axis: usize| steps.iter().map(|s| s.get(axis).and_then(|s| s.get(c)).copied().unwrap_or(0.0)).collect::<Vec<f32>>();
        solve(gw, gh, &roles, &part(0), &part(1), ctl)
    });
    ctl.check()?;
    Ok(planes.into_iter().map(|p| (0..bw * bh).map(|k| p.get((k / bw + 1) * gw + k % bw + 1).copied().unwrap_or(0.0)).collect()).collect())
}

#[derive(Clone, Copy, PartialEq)]
enum Cell {
    Free,
    /// A known pixel: its correction is zero.
    Fixed,
    /// No image there.
    Absent,
}

/// The correction `u` on the free cells whose differences come closest (least squares) to
/// `u(x+1, y) − u(x, y) = right` and `u(x, y+1) − u(x, y) = down`: successive over-relaxation, each
/// level started from a half-size one.
fn solve(w: usize, h: usize, roles: &[Cell], right: &[f32], down: &[f32], ctl: &Interrupt) -> Vec<f32> {
    let mut u = vec![0.0f32; w * h];
    let small = w.min(h) < 12;
    let at = |b: &[f32], j: usize| b.get(j).copied().unwrap_or(0.0);
    if !small && !ctl.cancelled() {
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        let get = |b: &[f32], x: usize, y: usize| if x < w { at(b, y * w + x) } else { 0.0 };
        let role = |x: usize, y: usize| if x < w { roles.get(y * w + x).copied().unwrap_or(Cell::Absent) } else { Cell::Absent };
        // From cell centre to cell centre: the step between the cells and half of those in them.
        let across = |b: &[f32], x: usize, y: usize, dx: usize, dy: usize| get(b, x + dx, y + dy) + 0.5 * (get(b, x, y) + get(b, x + 2 * dx, y + 2 * dy));
        let cells: Vec<(Cell, f32, f32)> = (0..cw * ch)
            .map(|i| {
                let (x, y) = (2 * (i % cw), 2 * (i / cw));
                let inside = [role(x, y), role(x + 1, y), role(x, y + 1), role(x + 1, y + 1)];
                let r = [Cell::Fixed, Cell::Free].into_iter().find(|r| inside.contains(r)).unwrap_or(Cell::Absent);
                (r, 0.5 * (across(right, x, y, 1, 0) + across(right, x, y + 1, 1, 0)), 0.5 * (across(down, x, y, 0, 1) + across(down, x + 1, y, 0, 1)))
            })
            .collect();
        let part = |f: fn(&(Cell, f32, f32)) -> f32| cells.iter().map(f).collect::<Vec<f32>>();
        let cu = solve(cw, ch, &cells.iter().map(|c| c.0).collect::<Vec<_>>(), &part(|c| c.1), &part(|c| c.2), ctl);
        for (i, (o, r)) in u.iter_mut().zip(roles).enumerate() {
            if *r == Cell::Free {
                *o = at(&cu, (i / w / 2) * cw + i % w / 2);
            }
        }
    }
    for _ in 0..if small { 200 } else { 60 } {
        if ctl.cancelled() {
            break;
        }
        for i in (0..w * h).filter(|i| roles.get(*i) == Some(&Cell::Free)) {
            let (x, y) = (i % w, i / w);
            let (mut sum, mut n) = (0.0f32, 0.0f32);
            let mut add = |j: usize, d: f32| {
                if roles.get(j).is_some_and(|r| *r != Cell::Absent) {
                    sum += at(&u, j) + d;
                    n += 1.0;
                }
            };
            if x + 1 < w {
                add(i + 1, -at(right, i));
            }
            if x > 0 {
                add(i - 1, at(right, i - 1));
            }
            if y + 1 < h {
                add(i + w, -at(down, i));
            }
            if y > 0 {
                add(i - w, at(down, i - w));
            }
            if n > 0.0
                && let Some(o) = u.get_mut(i)
            {
                *o += 1.7 * (sum / n - *o);
            }
        }
    }
    u
}
