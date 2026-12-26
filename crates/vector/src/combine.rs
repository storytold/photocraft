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
    // carries (a corner with collinear handles, a smooth knot with a retracted handle): a knot that came
    // through untouched keeps its own flag.
    let mut flags: HashMap<[u64; 6], bool> = HashMap::new();
    for k in path.subpaths.iter().flat_map(|sp| &sp.knots) {
        flags.entry(key(k)).or_insert(k.smooth);
    }
    let subpaths = acc
        .0
        .subpaths
        .iter()
        .enumerate()
        .map(|(i, sp)| {
            let mut sp = from_geom(sp, if i == 0 { PathOp::Combine } else { PathOp::Exclude });
            for k in &mut sp.knots {
                if let Some(&smooth) = flags.get(&key(k)) {
                    k.smooth = smooth;
                }
            }
            sp
        })
        .collect();
    Some(Path { subpaths, fill_rule: FillRule::NonZero, inverted: path.inverted })
}

/// A knot's anchor and handles as exact bits (`-0.0` read as `0.0`), to find a knot the boolean left alone.
fn key(k: &Knot) -> [u64; 6] {
    let bits = |v: f64| (v + 0.0).to_bits();
    [k.anchor.x, k.anchor.y, k.in_ctrl.x, k.in_ctrl.y, k.out_ctrl.x, k.out_ctrl.y].map(bits)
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
