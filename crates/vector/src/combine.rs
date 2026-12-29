//! Path operations baked into plain outlines without leaving the curves: the components are combined
//! by craft-pathops' boolean, so what stays of a curve is a piece of that curve and the anchors
//! outside the overlaps survive (Merge Shape Components, #33964).

use std::collections::HashMap;

use craft_geom::{Anchor, AnchorKind, FillRule as GeomRule, PathData, Point as GeomPoint, SubPath};
use craft_pathops::{BoolOp, DEFAULT_PRECISION, try_boolean_checked};
use photocraft_doc::{FillRule, Knot, Path, PathOp, Subpath};
use photocraft_geom::Point;

/// The most work [`combined_outlines`] takes on, in knots times runs of one operation (each run sweeps
/// the whole outline once more). That is a second or so; more is left to the caller.
const MAX_WORK: usize = 100_000;
/// The most knots whatever their operations: a pasted trace of a photo is left to the caller too.
const MAX_KNOTS: usize = 10_000;

/// A filled area and the rule that fills it.
type Area = (PathData, GeomRule);

/// `path` with its path operations applied: simple closed outlines covering the same area, the first
/// one combined and the others (holes, separate parts) excluded from it. Open subpaths count as closed.
/// An empty area gives an empty path; inversion is kept. `None` when the curves can't be combined
/// reliably (degenerate or non-finite geometry, too many knots).
pub fn combined_outlines(path: &Path) -> Option<Path> {
    let rule = match path.fill_rule {
        FillRule::NonZero => GeomRule::NonZero,
        FillRule::EvenOdd => GeomRule::EvenOdd,
    };
    // Runs of components with the same operation.
    let mut runs: Vec<(PathOp, Vec<Area>)> = Vec::new();
    for c in path.components() {
        let subpaths = path.subpaths.get(c.clone()).unwrap_or_default().iter().map(to_geom).collect();
        let (op, area) = (path.effective_op(c.start), (PathData::new(subpaths), rule));
        match runs.last_mut() {
            Some((o, run)) if *o == op => run.push(area),
            _ => runs.push((op, vec![area])),
        }
    }
    let knots: usize = path.subpaths.iter().map(|sp| sp.knots.len()).sum();
    if knots > MAX_KNOTS || knots.saturating_mul(runs.len()) > MAX_WORK {
        return None;
    }
    // The first component combines with nothing, which also resolves a lone one's self-overlaps.
    let mut acc = (PathData::default(), rule);
    for (op, mut run) in runs {
        // x - b - c = x - (b + c), and the other operations are associative: a run is combined in pairs
        // first, so a shape with hundreds of components isn't swept once for each.
        let (within, onto) = match op {
            PathOp::Combine | PathOp::Join => (BoolOp::Union, BoolOp::Union),
            PathOp::Subtract => (BoolOp::Union, BoolOp::Difference),
            PathOp::Intersect => (BoolOp::Intersect, BoolOp::Intersect),
            PathOp::Exclude => (BoolOp::Xor, BoolOp::Xor),
        };
        while run.len() > 1 {
            run = run.chunks(2).map(|c| if let [a, b] = c { apply(a, b, within) } else { c.first().cloned() }).collect::<Option<_>>()?;
        }
        acc = apply(&acc, run.first()?, onto)?;
    }
    // The boolean derives a knot's kind from its handles, which can differ from the flag the user's knot
    // carries (a corner with collinear handles, a smooth knot with a retracted handle). A knot that still
    // sits on an input anchor keeps that knot's flag, whatever the cuts did to its handles or the winding
    // did to their order.
    let mut index: HashMap<(i64, i64), Vec<Input>> = HashMap::new();
    for k in path.subpaths.iter().flat_map(|sp| &sp.knots) {
        let a =
            Anchor::with_handles(GeomPoint::new(k.anchor.x, k.anchor.y), GeomPoint::new(k.in_ctrl.x, k.in_ctrl.y), GeomPoint::new(k.out_ctrl.x, k.out_ctrl.y));
        let handles = usize::from(a.has_in()) + usize::from(a.has_out());
        index.entry(cell(k.anchor)).or_default().push(Input { at: k.anchor, smooth: k.smooth, handles, ctrls: (a.h_in, a.h_out) });
    }
    let subpaths = acc
        .0
        .subpaths
        .iter()
        .enumerate()
        .map(|(i, sp)| {
            let mut out = from_geom(sp, if i == 0 { PathOp::Combine } else { PathOp::Exclude });
            for (k, a) in out.knots.iter_mut().zip(&sp.anchors) {
                let Some((input, keeps)) = source_input(&index, k.anchor, a) else { continue };
                // A knot whose handles are the ones it had, or those cut shorter by a crossing along its
                // curves (in either order: a hole winds the other way), was not met by another curve,
                // however its handles line up: it keeps its flag. Where input knots of two components
                // share the anchor, it is the flag of the one whose curves it has.
                if keeps {
                    k.smooth = input.smooth;
                    continue;
                }
                // A smooth knot another curve met (a crossing on it) is a corner now: its handles are two
                // curves' that don't line up, or an edge of the other shape took one of them.
                let handles = usize::from(a.has_in()) + usize::from(a.has_out());
                let met = a.kind != AnchorKind::Smooth && (handles == 2 || handles < input.handles);
                k.smooth = input.smooth && !met;
            }
            out
        })
        .collect();
    Some(Path { subpaths, fill_rule: FillRule::NonZero, inverted: path.inverted })
}

/// A knot of the input: where it is, its flag and how many of its handles stand out of the anchor.
struct Input {
    at: Point,
    smooth: bool,
    handles: usize,
    /// The in and out handle points as the boolean sees them (the anchor itself for a retracted handle).
    ctrls: (GeomPoint, GeomPoint),
}

impl Input {
    /// Whether `a` is this knot with its own curves: each of its two handles is the input's, or the input's
    /// cut short by a crossing further along (same direction, not longer), in the same or the swapped order.
    fn keeps(&self, a: &Anchor) -> bool {
        let at = GeomPoint::new(self.at.x, self.at.y);
        let near = |p: GeomPoint, q: GeomPoint| (p.x - q.x).abs() <= SAME_ANCHOR && (p.y - q.y).abs() <= SAME_ANCHOR;
        // `out` is the handle point of the output knot, `inp` the one it came from.
        let same = |out: GeomPoint, inp: GeomPoint| {
            if near(out, inp) {
                return true;
            }
            let (vo, vi) = (out - at, inp - at);
            let (lo, li) = (vo.hypot(), vi.hypot());
            // A cut handle is a piece of the input's: it points the same way and is shorter.
            lo > SAME_ANCHOR && li > SAME_ANCHOR && lo <= li && vo.dot(vi) > 0.0 && vo.cross(vi).abs() <= SAME_ANCHOR * lo * li
        };
        let (i, o) = self.ctrls;
        (same(a.h_in, i) && same(a.h_out, o)) || (same(a.h_in, o) && same(a.h_out, i))
    }
}

/// Two anchors this close (per axis) are the same one: the boolean recomputes points in floating point.
const SAME_ANCHOR: f64 = 1e-6;

/// The grid cell of an anchor, [`SAME_ANCHOR`] wide.
fn cell(p: Point) -> (i64, i64) {
    ((p.x / SAME_ANCHOR).floor() as i64, (p.y / SAME_ANCHOR).floor() as i64)
}

/// The input knot the output knot `a` at `at` came from, if there is one within [`SAME_ANCHOR`], and
/// whether `a` is that knot with its own curves ([`Input::keeps`]). Where several input knots share the
/// anchor (two components touching there), the one `a` keeps its curves of wins, the nearest of them
/// first; when none does, the nearest one is the best guess.
fn source_input<'a>(index: &'a HashMap<(i64, i64), Vec<Input>>, at: Point, a: &Anchor) -> Option<(&'a Input, bool)> {
    let (cx, cy) = cell(at);
    let mut best: Option<(f64, &Input)> = None;
    let mut kept: Option<(f64, &Input)> = None;
    for x in [cx.saturating_sub(1), cx, cx.saturating_add(1)] {
        for y in [cy.saturating_sub(1), cy, cy.saturating_add(1)] {
            for input in index.get(&(x, y)).into_iter().flatten() {
                let d = (input.at.x - at.x).abs().max((input.at.y - at.y).abs());
                if d > SAME_ANCHOR {
                    continue;
                }
                if best.is_none_or(|(b, _)| d < b) {
                    best = Some((d, input));
                }
                if kept.is_none_or(|(b, _)| d < b) && input.keeps(a) {
                    kept = Some((d, input));
                }
            }
        }
    }
    match (kept, best) {
        (Some((_, input)), _) => Some((input, true)),
        (None, Some((_, input))) => Some((input, false)),
        (None, None) => None,
    }
}

fn apply(a: &Area, b: &Area, op: BoolOp) -> Option<Area> {
    // The result's outlines are simple, with holes winding the other way.
    Some((try_boolean_checked(&a.0, a.1, &b.0, b.1, op, DEFAULT_PRECISION).ok()?, GeomRule::NonZero))
}

fn to_geom(sp: &Subpath) -> SubPath {
    let p = |p: Point| GeomPoint::new(p.x, p.y);
    SubPath::new(sp.knots.iter().map(|k| Anchor::with_handles(p(k.anchor), p(k.in_ctrl), p(k.out_ctrl))).collect(), true)
}

fn from_geom(sp: &SubPath, op: PathOp) -> Subpath {
    let p = |p: GeomPoint| Point::new(p.x, p.y);
    let knots = sp.anchors.iter().map(|a| Knot { anchor: p(a.p), in_ctrl: p(a.h_in), out_ctrl: p(a.h_out), smooth: a.kind == AnchorKind::Smooth }).collect();
    Subpath { closed: true, knots, op }
}
