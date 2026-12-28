//! Round Corners for any path (#9820): every corner anchor of a path, between straight or curved
//! segments, becomes an arc tangent to both of its segments. Live shapes keep their own radius
//! ([`crate::shapes::round_corners`]); this one-shot edit is for paths drawn with the Pen, custom
//! shapes, combined shapes and converted type.

use photocraft_doc::{Knot, Path, Subpath};
use photocraft_geom::Point;

use crate::shapes::fillet;

/// A cubic segment `[p0, c1, c2, p3]`.
type Cubic = [Point; 4];

/// Steps along a curved segment when measuring its length.
const SAMPLES: usize = 32;

/// `path` with every corner anchor rounded by an arc of radius `r` tangent to both of its
/// segments, which are cut at the arc's ends (a curve split where the arc meets it). Next to a
/// curved segment the arc's ends are solved on the curves, so the arc has radius `r` there too; a
/// capped radius, or a corner where no such arc fits, cuts at the distance worked out from the
/// segments' start tangents instead. An anchor is a
/// corner unless it is marked smooth, and it is rounded only where its segments meet at an angle:
/// the ends of an open subpath, anchors where the path runs straight on or folds back, and anchors
/// next to a zero-length segment stay as they are. Each radius is capped so the arc's ends stay
/// within half of each neighbouring segment's length (two roundings never overlap), as
/// [`fillet`] caps it for a polygon. `r <= 0` or NaN leaves the path unchanged. Subpath
/// operations, the fill rule and inversion are kept.
pub fn round_path_corners(path: &Path, r: f64) -> Path {
    if r.is_nan() || r <= 0.0 {
        return path.clone();
    }
    Path { subpaths: path.subpaths.iter().map(|sp| round_subpath(sp, r)).collect(), fill_rule: path.fill_rule, inverted: path.inverted }
}

/// How many anchors of `path` [`round_path_corners`] would round with radius `r`.
pub fn roundable_corners(path: &Path, r: f64) -> usize {
    if r.is_nan() || r <= 0.0 {
        return 0;
    }
    path.subpaths.iter().map(|sp| corner_cuts(sp, &sp.segments(), r).iter().flatten().count()).sum()
}

/// The segment arriving at knot `i` of a subpath with `m` segments.
fn incoming(i: usize, m: usize, closed: bool) -> Option<usize> {
    match i {
        0 if closed => m.checked_sub(1),
        0 => None,
        _ => (i <= m).then_some(i - 1),
    }
}

/// The segment leaving knot `i` of a subpath with `m` segments.
fn outgoing(i: usize, m: usize) -> Option<usize> {
    (i < m).then_some(i)
}

/// Where a corner's rounding cuts its two segments: the parameter on the incoming segment run
/// backwards from the corner (`back`), and on the outgoing one (`ahead`).
#[derive(Clone, Copy)]
struct Cut {
    back: f64,
    ahead: f64,
    /// Where the cuts were solved on the curves: the arc's centre, and the corner's turn (+1 for a
    /// left turn, -1 for a right one), the way the arc runs around that centre.
    circle: Option<(Point, f64)>,
}

/// For each knot of `sp` (whose segments are `segs`), where the rounding with radius `r` cuts its
/// two segments, or `None` where the knot stays as it is.
fn corner_cuts(sp: &Subpath, segs: &[Cubic], r: f64) -> Vec<Option<Cut>> {
    let m = segs.len();
    sp.knots
        .iter()
        .enumerate()
        .map(|(i, k)| {
            if k.smooth {
                return None;
            }
            let (a, b) = (incoming(i, m, sp.closed)?, outgoing(i, m)?);
            if a == b {
                return None;
            }
            let (inc, out) = (segs.get(a)?, segs.get(b)?);
            let v = [k.anchor.x, k.anchor.y];
            let back = start_dir(&reversed(inc))?;
            let ahead = start_dir(out)?;
            let (l_in, l_out) = (length(inc), length(out));
            let prev = [v[0] + back[0] * l_in, v[1] + back[1] * l_in];
            let next = [v[0] + ahead[0] * l_out, v[1] + ahead[1] * l_out];
            let f = fillet(prev, v, next, r)?;
            let t = (f.from[0] - v[0]).hypot(f.from[1] - v[1]);
            if !(t.is_finite() && t > 1e-9) {
                return None;
            }
            let rev = reversed(inc);
            let approx = Cut { back: param_at(&rev, t), ahead: param_at(out, t), circle: None };
            if (is_line(inc) && is_line(out)) || f.radius < r * (1.0 - 1e-9) {
                return Some(approx);
            }
            let turn = -back[0] * ahead[1] + back[1] * ahead[0];
            Some(
                solve_arc(&rev, out, r, turn.signum(), approx)
                    .filter(|c| length(&sub(&rev, 0.0, c.back)) <= l_in / 2.0 + 1e-9 && length(&sub(out, 0.0, c.ahead)) <= l_out / 2.0 + 1e-9)
                    .unwrap_or(approx),
            )
        })
        .collect()
}

/// The unit direction in which `c` runs at `t`, `None` where it has none.
fn tangent(c: &Cubic, t: f64) -> Option<[f64; 2]> {
    let (head, tail) = split(c, t.clamp(0.0, 1.0));
    start_dir(&tail).or_else(|| start_dir(&reversed(&head)).map(|d| [-d[0], -d[1]]))
}

/// The cuts of a corner between a curved segment and another segment at which an arc of radius `r`
/// touches both: the point at `back` on `rev` (the incoming segment run backwards from the corner)
/// and at `ahead` on `out` lie `r` from one centre, along the normal on the inner side of the turn
/// (`turn`: +1 for a left turn, -1 for a right one). Newton's method from `start`; `None` when it
/// does not settle inside both segments.
fn solve_arc(rev: &Cubic, out: &Cubic, r: f64, turn: f64, start: Cut) -> Option<Cut> {
    if turn == 0.0 {
        return None;
    }
    // The inner normal of a direction of travel `d`: its left for a left turn, its right otherwise.
    let inner = |d: [f64; 2]| [-d[1] * turn, d[0] * turn];
    let centre_gap = |u: f64, v: f64| -> Option<[f64; 2]> {
        // Travel runs towards the corner on the incoming segment, against `rev`.
        let ti = tangent(rev, u)?;
        let ni = inner([-ti[0], -ti[1]]);
        let no = inner(tangent(out, v)?);
        let (p, q) = (eval(rev, u), eval(out, v));
        Some([p.x + ni[0] * r - q.x - no[0] * r, p.y + ni[1] * r - q.y - no[1] * r])
    };
    let (mut u, mut v) = (start.back, start.ahead);
    let h = 1e-7;
    for _ in 0..40 {
        let f = centre_gap(u, v)?;
        if f[0].hypot(f[1]) < 1e-7 * r.max(1.0) {
            if !(u > 0.0 && u < 1.0 && v > 0.0 && v < 1.0) {
                return None;
            }
            let q = eval(out, v);
            let no = inner(tangent(out, v)?);
            return Some(Cut { back: u, ahead: v, circle: Some((Point::new(q.x + no[0] * r, q.y + no[1] * r), turn)) });
        }
        let fu = centre_gap(u + h, v)?;
        let fv = centre_gap(u, v + h)?;
        let j = [[(fu[0] - f[0]) / h, (fv[0] - f[0]) / h], [(fu[1] - f[1]) / h, (fv[1] - f[1]) / h]];
        let det = j[0][0] * j[1][1] - j[0][1] * j[1][0];
        if !det.is_finite() || det.abs() < 1e-12 {
            return None;
        }
        let du = (f[0] * j[1][1] - f[1] * j[0][1]) / det;
        let dv = (j[0][0] * f[1] - j[1][0] * f[0]) / det;
        u = (u - du).clamp(1e-9, 1.0 - 1e-9);
        v = (v - dv).clamp(1e-9, 1.0 - 1e-9);
    }
    None
}

/// [`round_path_corners`] of one subpath.
fn round_subpath(sp: &Subpath, r: f64) -> Subpath {
    let segs = sp.segments();
    let m = segs.len();
    let cuts = corner_cuts(sp, &segs, r);
    if cuts.iter().all(Option::is_none) {
        return sp.clone();
    }
    // Each segment's part that stays: from parameter `.0` to `.1`.
    let mut keep = vec![(0.0_f64, 1.0_f64); m];
    for (i, cut) in cuts.iter().enumerate() {
        let (Some(cut), Some(a), Some(b)) = (*cut, incoming(i, m, sp.closed), outgoing(i, m)) else { continue };
        if let Some(span) = keep.get_mut(a) {
            span.1 = 1.0 - cut.back;
        }
        if let Some(span) = keep.get_mut(b) {
            span.0 = cut.ahead;
        }
    }
    let trimmed: Vec<Cubic> = segs.iter().zip(&keep).map(|(c, &(a, b))| sub(c, a, b.max(a))).collect();
    // A segment cut at both ends down to a point (two capped roundings meeting at its middle):
    // its two cut knots become one.
    let collapsed = |j: usize| {
        let both_cut = sp.knots.len() > 1 && cuts.get(j).copied().flatten().is_some() && cuts.get((j + 1) % sp.knots.len()).copied().flatten().is_some();
        both_cut && trimmed.get(j).is_some_and(is_point)
    };
    // Each knot, with whether it is to be merged with the one after it.
    let mut knots: Vec<(Knot, bool)> = Vec::with_capacity(sp.knots.len() + cuts.iter().flatten().count());
    for (i, k) in sp.knots.iter().enumerate() {
        let (ia, ib) = (incoming(i, m, sp.closed), outgoing(i, m));
        let inc = ia.and_then(|a| trimmed.get(a));
        let out = ib.and_then(|b| trimmed.get(b));
        match (cuts.get(i).copied().flatten(), ia, ib, inc, out) {
            (Some(cut), Some(a), Some(b), Some(inc), Some(out)) => {
                let (from, to) = (inc[3], out[0]);
                // A solved arc over half a turn: one cubic cannot follow it, so it is drawn on its
                // circle in quarter turns at most.
                if let Some(pieces) = cut.circle.and_then(|(centre, turn)| major_arc(centre, turn, from, to)) {
                    let mut in_ctrl = inc[2];
                    for (j, piece) in pieces.iter().enumerate() {
                        knots.push((Knot { anchor: piece[0], in_ctrl, out_ctrl: piece[1], smooth: j > 0 }, false));
                        in_ctrl = piece[2];
                    }
                    let h_to = in_ctrl;
                    knots.push((Knot { anchor: to, in_ctrl: h_to, out_ctrl: out[1], smooth: false }, collapsed(b)));
                    continue;
                }
                // The tangents at the cuts come from the untrimmed segments, which still have a
                // direction where the trimmed one has shrunk to a point.
                let tangents = match (segs.get(a), keep.get(a), segs.get(b), keep.get(b)) {
                    (Some(si), Some(ki), Some(so), Some(ko)) => start_dir(&reversed(&sub(si, 0.0, ki.1.max(ki.0)))).zip(start_dir(&sub(so, ko.0, 1.0))),
                    _ => None,
                };
                let (h_from, h_to) = tangents.map_or((from, to), |(back, ahead)| arc_handles(from, to, back, ahead));
                knots.push((Knot { anchor: from, in_ctrl: inc[2], out_ctrl: h_from, smooth: false }, false));
                knots.push((Knot { anchor: to, in_ctrl: h_to, out_ctrl: out[1], smooth: false }, collapsed(b)));
            }
            _ => knots.push((
                Knot { anchor: k.anchor, in_ctrl: inc.map_or(k.in_ctrl, |c| c[2]), out_ctrl: out.map_or(k.out_ctrl, |c| c[1]), smooth: k.smooth },
                false,
            )),
        }
    }
    let mut merged: Vec<Knot> = Vec::with_capacity(knots.len());
    let mut join_next = false;
    for (knot, join) in knots {
        match (join_next, merged.last_mut()) {
            (true, Some(prev)) => prev.out_ctrl = knot.out_ctrl,
            _ => merged.push(knot),
        }
        join_next = join;
    }
    // The last knot's partner is the first one.
    if join_next
        && merged.len() > 1
        && let Some(last) = merged.pop()
        && let Some(first) = merged.first_mut()
    {
        first.in_ctrl = last.in_ctrl;
    }
    Subpath { closed: sp.closed, knots: merged, op: sp.op }
}

/// The handles of the arc from `a` (where the incoming segment is cut) to `b` (where the outgoing
/// one is): along each segment's direction there, towards the corner, sized so a symmetric corner
/// gets a circular arc (handles `4/3·tan(sweep/4)·r` long, as [`crate::shapes::round_corners`]
/// draws them). `back` is the unit direction in which the incoming segment leaves `a` away from
/// the corner, `ahead` the one in which the outgoing segment leaves `b`.
fn arc_handles(a: Point, b: Point, back: [f64; 2], ahead: [f64; 2]) -> (Point, Point) {
    // Travel direction at `a` (towards the corner), and the direction from `b` back to the corner.
    let da = [-back[0], -back[1]];
    let db = [-ahead[0], -ahead[1]];
    let (wx, wy) = (b.x - a.x, b.y - a.y);
    let chord = wx.hypot(wy);
    // Where the two tangents meet: a + s·da = b + q·db.
    let cross = da[0] * db[1] - da[1] * db[0];
    let (s, q) = if cross.abs() > 1e-12 { ((wx * db[1] - wy * db[0]) / cross, (wx * da[1] - wy * da[0]) / cross) } else { (-1.0, -1.0) };
    let sweep = (da[0] * ahead[0] + da[1] * ahead[1]).clamp(-1.0, 1.0).acos();
    let (ha, hb) = if s > 0.0 && q > 0.0 && sweep > 1e-9 && sweep < std::f64::consts::PI - 1e-9 {
        let k = 4.0 / 3.0 * (sweep / 4.0).tan() / (sweep / 2.0).tan();
        (s * k, q * k)
    } else {
        (chord / 3.0, chord / 3.0)
    };
    (Point::new(a.x + da[0] * ha, a.y + da[1] * ha), Point::new(b.x + db[0] * hb, b.y + db[1] * hb))
}

/// The arc around `centre` from `a` to `b`, running the way of `turn` (+1: the angle grows, -1: it
/// shrinks), as cubic pieces of at most a quarter turn each, when it sweeps half a turn or more;
/// `None` for a shorter arc, which [`arc_handles`] draws as one cubic.
fn major_arc(centre: Point, turn: f64, a: Point, b: Point) -> Option<Vec<Cubic>> {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};
    let radius = dist(centre, a);
    let start = (a.y - centre.y).atan2(a.x - centre.x);
    let end = (b.y - centre.y).atan2(b.x - centre.x);
    let sweep = ((end - start) * turn).rem_euclid(TAU);
    if !(radius.is_finite() && radius > 1e-9 && sweep.is_finite() && sweep >= PI - 1e-9) {
        return None;
    }
    let n = (sweep / FRAC_PI_2).ceil().max(1.0);
    let step = sweep / n;
    let handle = 4.0 / 3.0 * (step / 4.0).tan() * radius;
    let on = |angle: f64| Point::new(centre.x + radius * angle.cos(), centre.y + radius * angle.sin());
    // The direction of travel at `angle`.
    let dir = |angle: f64| [-angle.sin() * turn, angle.cos() * turn];
    let count = n as usize;
    Some(
        (0..count)
            .map(|j| {
                let (t0, t1) = (start + turn * step * j as f64, start + turn * step * (j + 1) as f64);
                let p0 = if j == 0 { a } else { on(t0) };
                let p3 = if j + 1 == count { b } else { on(t1) };
                let (d0, d1) = (dir(t0), dir(t1));
                [p0, Point::new(p0.x + d0[0] * handle, p0.y + d0[1] * handle), Point::new(p3.x - d1[0] * handle, p3.y - d1[1] * handle), p3]
            })
            .collect(),
    )
}

/// A segment shrunk to a point: all of its control points, not only its ends, coincide (a loop
/// can start and end at one point).
fn is_point(c: &Cubic) -> bool {
    c.iter().all(|p| dist(*p, c[0]) < 1e-6)
}

/// A straight segment: both handles retracted.
fn is_line(c: &Cubic) -> bool {
    c[1] == c[0] && c[2] == c[3]
}

fn lerp(a: Point, b: Point, t: f64) -> Point {
    Point::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
}

fn dist(a: Point, b: Point) -> f64 {
    (b.x - a.x).hypot(b.y - a.y)
}

/// `c` run the other way.
fn reversed(c: &Cubic) -> Cubic {
    [c[3], c[2], c[1], c[0]]
}

/// Unit direction in which `c` leaves its start (its first handle, else the next point that
/// differs from the start); `None` for a segment of zero length.
fn start_dir(c: &Cubic) -> Option<[f64; 2]> {
    [c[1], c[2], c[3]].iter().find_map(|p| {
        let (dx, dy) = (p.x - c[0].x, p.y - c[0].y);
        let l = dx.hypot(dy);
        (l > 1e-9 && l.is_finite()).then(|| [dx / l, dy / l])
    })
}

/// `c` split at `t` by de Casteljau.
fn split(c: &Cubic, t: f64) -> (Cubic, Cubic) {
    let [p0, p1, p2, p3] = *c;
    let (a, b, e) = (lerp(p0, p1, t), lerp(p1, p2, t), lerp(p2, p3, t));
    let (d, f) = (lerp(a, b, t), lerp(b, e, t));
    let mid = lerp(d, f, t);
    ([p0, a, d, mid], [mid, f, e, p3])
}

/// The part of `c` from parameter `a` to `b` (`0 <= a <= b <= 1`); a straight segment stays
/// straight, with retracted handles.
fn sub(c: &Cubic, a: f64, b: f64) -> Cubic {
    if is_line(c) {
        let p = if a > 0.0 { lerp(c[0], c[3], a) } else { c[0] };
        let q = if b < 1.0 { lerp(c[0], c[3], b) } else { c[3] };
        return [p, p, q, q];
    }
    match (a > 0.0, b < 1.0) {
        (false, false) => *c,
        (false, true) => split(c, b).0,
        (true, false) => split(c, a).1,
        (true, true) => {
            let rest = split(c, a).1;
            let span = 1.0 - a;
            if span <= 1e-12 { rest } else { split(&rest, ((b - a) / span).clamp(0.0, 1.0)).0 }
        }
    }
}

/// The point of `c` at `t`; on a straight segment `t` runs linearly along it, as in [`sub`] and
/// [`param_at`], so a parameter solved here cuts the segment at the same point.
fn eval(c: &Cubic, t: f64) -> Point {
    if is_line(c) {
        return lerp(c[0], c[3], t);
    }
    split(c, t).0[3]
}

/// Length of `c` (exact for a straight segment, else over [`SAMPLES`] chords).
fn length(c: &Cubic) -> f64 {
    if is_line(c) {
        return dist(c[0], c[3]);
    }
    let mut last = c[0];
    let mut total = 0.0;
    for i in 1..=SAMPLES {
        let p = eval(c, i as f64 / SAMPLES as f64);
        total += dist(last, p);
        last = p;
    }
    total
}

/// The parameter of `c` at distance `d` along it from its start (measured as [`length`] does).
fn param_at(c: &Cubic, d: f64) -> f64 {
    if is_line(c) {
        let l = dist(c[0], c[3]);
        return if l > 0.0 { (d / l).clamp(0.0, 1.0) } else { 0.0 };
    }
    let mut last = c[0];
    let mut run = 0.0;
    for i in 1..=SAMPLES {
        let p = eval(c, i as f64 / SAMPLES as f64);
        let step = dist(last, p);
        if run + step >= d {
            let f = if step > 0.0 { ((d - run) / step).clamp(0.0, 1.0) } else { 0.0 };
            return ((i - 1) as f64 + f) / SAMPLES as f64;
        }
        run += step;
        last = p;
    }
    1.0
}

#[cfg(test)]
#[path = "corners_tests.rs"]
mod corners_tests;
