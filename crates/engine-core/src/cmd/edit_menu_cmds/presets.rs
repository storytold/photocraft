use super::{CustomShape, Deserialize, Document, EngineError, LayerContent, LayerId, Path, Result, Serialize, Session, Value, bad, json, str_or};
use crate::preset_store::PresetStoreExt;
use crate::presets::{PresetsExt, shapes};
use photocraft_doc::vector::{PathOp, Subpath};

// ------------------------------------------------------------------ Define Brush / Custom Shape

/// Whether `name` is one File > New gives: "Untitled" or "Untitled-<n>".
fn untitled(name: &str) -> bool {
    name == "Untitled" || name.strip_prefix("Untitled-").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The next "Sampled Brush N" number. It counts the defaults stored this session; presets that merely share the name
/// don't raise it (#18228). A number a preset already uses is skipped, since storing under that name would replace that
/// preset; the store matches names ignoring ASCII case, so this does too.
fn next_sampled(s: &Session) -> u32 {
    let mut number = s.tools.sampled_brushes.saturating_add(1);
    while s.tools.presets.iter().any(|b| b.name.eq_ignore_ascii_case(&format!("Sampled Brush {number}"))) {
        number = number.saturating_add(1);
    }
    number
}

/// The name Define Brush Preset gives a brush without one, which its dialog starts from: the active document's name as
/// it is stored (#14278), or "Sampled Brush N" for a document still named "Untitled" or "Untitled-<n>" (#18228). A
/// document name a preset already has becomes "<name> 2", "<name> 3"…, the first free one, since storing under a taken
/// name would replace that preset; the store matches names ignoring ASCII case, so this does too.
pub fn brush_default_name(s: &Session) -> String {
    default_name(s).0
}

/// `brush_default_name` and whether it is the "Sampled Brush N" default of an "Untitled" document, not a document's name.
fn default_name(s: &Session) -> (String, bool) {
    // The command trims the name it stores, so the document's name is trimmed here, before the taken check.
    let Some(name) = s.active().map(|st| st.doc.name.trim()).filter(|name| !name.is_empty() && !untitled(name)) else {
        return (format!("Sampled Brush {}", next_sampled(s)), true);
    };
    let taken = |candidate: &str| s.tools.presets.iter().any(|b| b.name.eq_ignore_ascii_case(candidate));
    if !taken(name) {
        return (name.to_string(), false);
    }
    ((2_u32..).map(|n| format!("{name} {n}")).find(|candidate| !taken(candidate)).unwrap_or_else(|| name.to_string()), false)
}

pub(super) fn define_brush_preset(s: &mut Session, p: &Value) -> Result<Value> {
    let typed = p.get("name").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty());
    let number = next_sampled(s);
    let sampled = format!("Sampled Brush {number}");
    let (default, is_sampled) = default_name(s);
    let name = typed.map_or_else(|| default.clone(), str::to_string);
    let defined = s.execute("brush.defineFromSelection", json!({"name": name}))?;
    // A default "Sampled Brush N" stored raises the count, also when the dialog sends it back unchanged; a name typed
    // over it, or a document named like it, does not.
    if is_sampled && name.eq_ignore_ascii_case(&sampled) {
        s.tools.sampled_brushes = number;
    }
    Ok(defined)
}

/// The path Define Custom Shape uses: `"work"`, `"layer"` (the active shape layer's path or the
/// active layer's vector mask), a saved path name, else the work path, the active shape layer or
/// the active layer's vector mask. Never the last saved path (#14285).
pub(crate) fn current_path(doc: &Document, active: Option<LayerId>, spec: Option<&str>) -> Option<Path> {
    let ok = |p: &Path| !p.subpaths.is_empty();
    match spec {
        Some("work") => return doc.work_path.clone().filter(ok),
        // A saved path may be named "layer" too: it is the one meant where the active layer has no path (#14285).
        Some("layer") if layer_path(doc, active).is_some() => return layer_path(doc, active).cloned(),
        Some(name) => return doc.paths.iter().find(|n| n.name == name).map(|n| n.path.clone()).filter(ok),
        None => {}
    }
    if let Some(p) = doc.work_path.clone().filter(ok) {
        return Some(p);
    }
    // Never "the last saved path": with nothing targeted the reference application greys the item (#14285).
    layer_path(doc, active).cloned()
}

/// The active layer's shape path, else its vector mask's path, when not empty.
fn layer_path(doc: &Document, active: Option<LayerId>) -> Option<&Path> {
    let ok = |p: &&Path| !p.subpaths.is_empty();
    let l = active.and_then(|id| doc.layer(id))?;
    let shape = match &l.content {
        LayerContent::Shape(sh) => Some(&sh.path).filter(ok),
        _ => None,
    };
    shape.or_else(|| l.vector_mask.as_ref().map(|v| &v.path).filter(ok))
}

/// Whether `p`'s area is the union of its shape components: no subpath after the first
/// subtracts, intersects or excludes (the first one always acts as "combine").
fn only_adds(p: &Path) -> bool {
    p.subpaths.iter().skip(1).all(|s| matches!(s.op, PathOp::Combine | PathOp::Join))
}

/// `targeted` stored together with the active layer's path, at their document positions, so the
/// stored shape fills the area of each. Subpath operations fold in order, so a part that
/// subtracts, intersects or excludes goes first and the part that only adds follows it as a shape
/// of its own; every subpath is closed. `None` when no order keeps both areas: both parts cut, one
/// is inverted, or their fill rules differ.
fn with_layer_path(layer: &Path, targeted: Path) -> Option<Path> {
    if layer.inverted || targeted.inverted || layer.fill_rule != targeted.fill_rule {
        return None;
    }
    let (mut out, rest) = if only_adds(&targeted) {
        (layer.clone(), targeted)
    } else if only_adds(layer) {
        (targeted, layer.clone())
    } else {
        return None;
    };
    let first = out.subpaths.len();
    out.subpaths.extend(rest.subpaths);
    if let Some(s) = out.subpaths.get_mut(first) {
        s.op = PathOp::Combine;
    }
    for s in &mut out.subpaths {
        s.closed = true;
    }
    Some(out)
}

pub(super) fn can_define_shape(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    current_path(&d.doc, d.active_layer, None).map(|_| ()).ok_or_else(|| "select a path or shape layer first".into())
}

/// The longest name Define Custom Shape stores, in characters; a longer name is cut (#14291).
pub const MAX_SHAPE_NAME: usize = 240;

/// The alert of Define Custom Shape for an empty or spaces-only name, titled "Shape Name" (#14291).
pub const SHAPE_NAME_REQUIRED: &str = "You must specify a name for the shape.";

/// The name Define Custom Shape stores for the `typed` one: as typed, spaces included, cut at [`MAX_SHAPE_NAME`]
/// characters (never inside one). `None` for an empty or spaces-only name, which is refused, also when only spaces are
/// left once it is cut.
pub fn custom_shape_name(typed: &str) -> Option<String> {
    let name: String = typed.chars().take(MAX_SHAPE_NAME).collect();
    (!name.trim().is_empty()).then_some(name)
}

/// Resolve exactly the path Define Custom Shape will store, including an explicitly
/// targeted path combined with the active layer's shape or vector mask.
pub fn custom_shape_path(doc: &Document, active: Option<LayerId>, spec: Option<&str>) -> Result<Path> {
    let path = current_path(doc, active, spec).ok_or_else(|| bad("edit.defineCustomShape", "no such path"))?;
    // A targeted work or saved path is stored together with the active shape layer's path or
    // vector mask; `"layer"` already names that layer's own path.
    Ok(plain_outlines(match spec.filter(|s| *s != "layer").and(layer_path(doc, active)) {
        Some(layer) => with_layer_path(layer, path).ok_or_else(|| {
            bad(
                "edit.defineCustomShape",
                "the targeted path and the active layer's path can't be stored as one shape: both subtract, intersect or exclude, one is inverted, or their fill rules differ",
            )
        })?,
        None => path,
    }))
}

/// What Define Custom Shape refuses to store, as in Photoshop (#14295).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShapeRefusal {
    /// A path with no area (a single anchor, a straight line): an alert says so ([`EMPTY_PATH`]).
    Empty,
    /// A path whose every subpath subtracts: nothing happens, with no alert.
    SubtractOnly,
}

/// The alert of a Define Custom Shape refused for a path with no area.
pub const EMPTY_PATH: &str = "Could not define the custom shape because the current path is empty.";

/// Why `path` can't be a custom shape, if it can't.
fn refusal(path: &Path) -> Option<ShapeRefusal> {
    if !path.subpaths.is_empty() && path.subpaths.iter().all(|sp| sp.op == PathOp::Subtract) {
        return Some(ShapeRefusal::SubtractOnly);
    }
    // Not measured, so they keep today's behaviour and are stored: a path made only of closed two-anchor subpaths (a
    // mixed path is judged as any other), and a path whose every subpath intersects (CodeRabbit on #16238).
    if !path.subpaths.is_empty()
        && (path.subpaths.iter().all(|sp| sp.closed && sp.knots.len() == 2) || path.subpaths.iter().all(|sp| sp.op == PathOp::Intersect))
    {
        return None;
    }
    if path.subpaths.iter().flat_map(|sp| &sp.knots).any(|k| [k.anchor, k.in_ctrl, k.out_ctrl].iter().any(|p| !p.x.is_finite() || !p.y.is_finite())) {
        return Some(ShapeRefusal::Empty);
    }
    // Each subpath is judged on its own: two separate straight lines enclose nothing, though their points together are
    // not on one line (#23968).
    let lines = photocraft_vector::flatten_path(path, 0.05);
    path.subpaths.iter().zip(&lines).all(|(sp, line)| encloses_nothing(sp, &line.pts)).then_some(ShapeRefusal::Empty)
}

/// Whether a subpath, flattened to `flat`, has every point on one line (or one point): nothing is enclosed. Not the
/// signed area, which cancels for a self-crossing outline like a bow tie that does cover pixels (CodeRabbit on #16238).
fn encloses_nothing(sp: &Subpath, flat: &[(f64, f64)]) -> bool {
    let mut pts = flat.to_vec();
    // A curve flattened to one piece keeps only its end points, so the handles that shape each segment count too: a path
    // whose anchors are on a line but whose handles bulge encloses area (CodeRabbit on #16238).
    let n = sp.knots.len();
    let segments = if sp.closed { n } else { n.saturating_sub(1) };
    for i in 0..segments {
        let (from, to) = (&sp.knots[i], &sp.knots[(i + 1) % n]);
        pts.extend([(from.out_ctrl.x, from.out_ctrl.y), (to.in_ctrl.x, to.in_ctrl.y)]);
    }
    let Some(&p0) = pts.first() else { return true };
    let far = pts.iter().copied().max_by(|a, b| ((a.0 - p0.0).hypot(a.1 - p0.1)).total_cmp(&((b.0 - p0.0).hypot(b.1 - p0.1)))).unwrap_or(p0);
    let len = (far.0 - p0.0).hypot(far.1 - p0.1);
    let off_line =
        if len <= 1e-9 { 0.0 } else { pts.iter().map(|p| ((p.0 - p0.0) * (far.1 - p0.1) - (p.1 - p0.1) * (far.0 - p0.0)).abs() / len).fold(0.0, f64::max) };
    // Collinear to floating-point noise only: a few dozen units in the last place of the largest coordinate, which
    // grows with the coordinates, not with the length of the line: a thin rectangle has area and is stored, however narrow and however long.
    let magnitude = pts.iter().fold(0.0_f64, |m, p| m.max(p.0.abs()).max(p.1.abs()));
    off_line <= 64.0 * f64::EPSILON * (1.0 + magnitude)
}

/// What Define Custom Shape would refuse for the path it would store on the active document (the menu checks this
/// before opening its dialog), `spec` being the targeted path. `None` when it would store a shape, or has no path.
pub fn define_custom_shape_refusal(s: &Session, spec: Option<&str>) -> Option<ShapeRefusal> {
    let d = s.active()?;
    refusal(&custom_shape_path(&d.doc, d.active_layer, spec).ok()?)
}

/// Stores the path as a new custom shape, after any of the same name (a taken name adds a second shape, #14291).
/// Without a `name` the shape is "Shape N"; an empty or spaces-only one is refused with [`SHAPE_NAME_REQUIRED`].
/// `after` names the shape it goes right after, in the same group (#31932); without it, or when it names no shape, the
/// new shape goes to the end, outside the groups.
pub(super) fn define_custom_shape(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "edit.defineCustomShape";
    let name = match p.get("name") {
        None | Some(Value::Null) => None,
        Some(Value::String(typed)) => Some(custom_shape_name(typed).ok_or_else(|| bad(CMD, SHAPE_NAME_REQUIRED))?),
        Some(_) => return Err(bad(CMD, "`name` must be text")),
    };
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let spec = p.get("path").and_then(Value::as_str);
    let path = custom_shape_path(&st.doc, st.active_layer, spec)?;
    if let Some(r) = refusal(&path) {
        return Err(match r {
            ShapeRefusal::Empty => EngineError::Other(EMPTY_PATH.into()),
            ShapeRefusal::SubtractOnly => bad(CMD, "the path only subtracts: there is no shape to define"),
        });
    }
    let name = name.unwrap_or_else(|| format!("Shape {}", shapes::defined_shapes(s).len() + 1));
    let shape = CustomShape { name: name.clone(), path };
    match p.get("after").and_then(|after| shapes::neighbour(s, after)) {
        Some(after) => shapes::insert_after(s, after, shape),
        None => s.edit_state.custom_shapes.push(shape),
    }
    Ok(json!({"name": name, "count": shapes::defined_shapes(s).len()}))
}

/// A custom shape is stored as plain outlines in one shape component, as in Photoshop (#14294): the path's operations
/// are applied first. Straight-edged paths are combined exactly, so a square keeps 4 anchors. A single subpath (an
/// ellipse keeps its smooth anchors), an open subpath, curves combined with operations and a path that combines to
/// nothing are stored as they are, as before.
fn plain_outlines(path: Path) -> Path {
    if path.subpaths.len() < 2 {
        return path;
    }
    outlines::combined(&path).unwrap_or(path)
}

/// The exact combination of a straight-edged path's subpath operations.
mod outlines {
    use std::collections::BTreeMap;

    use photocraft_doc::{FillRule, Knot, Path, PathOp, Subpath};

    type Pt = (f64, f64);
    type Key = (i64, i64);

    /// More edges than this keep the path as it is (the pairwise split is quadratic).
    const MAX_EDGES: usize = 2000;
    /// Parameter slack along an edge for a crossing at its end.
    const T: f64 = 1e-9;
    /// The most winding-edge evaluations the boundary classification may take (pieces x edges x the samples per piece);
    /// beyond it the path stays as it is instead of blocking the command (CodeRabbit on #16189).
    const WORK_BUDGET: usize = 20_000_000;
    /// The sampling distances beside a piece: a boundary counts only when both give the same answer, so a feature
    /// narrower than the larger one is left alone rather than misread.
    const SAMPLE_OFFSETS: [f64; 2] = [1e-4, 1e-6];

    fn sub(a: Pt, b: Pt) -> Pt {
        (a.0 - b.0, a.1 - b.1)
    }
    fn cross(a: Pt, b: Pt) -> f64 {
        a.0 * b.1 - a.1 * b.0
    }
    fn dot(a: Pt, b: Pt) -> f64 {
        a.0 * b.0 + a.1 * b.1
    }
    fn key(p: Pt) -> Key {
        ((p.0 * 1e6).round() as i64, (p.1 * 1e6).round() as i64)
    }

    /// The plain outlines of `path`: one component, a combined first subpath and joined others whose winding cuts the
    /// holes. `None` when the path has curves or open subpaths, is too large, or covers nothing.
    pub(super) fn combined(path: &Path) -> Option<Path> {
        let straight = |k: &Knot| k.in_ctrl == k.anchor && k.out_ctrl == k.anchor;
        if path.subpaths.iter().any(|sp| !sp.closed || !sp.knots.iter().all(straight)) {
            return None;
        }
        let polys: Vec<Vec<Pt>> = path.subpaths.iter().map(|sp| sp.knots.iter().map(|k| (k.anchor.x, k.anchor.y)).collect()).collect();
        let edges: Vec<(Pt, Pt)> =
            polys.iter().flat_map(|p| (0..p.len()).map(move |i| (p[i], p[(i + 1) % p.len()]))).filter(|(a, b)| key(*a) != key(*b)).collect();
        if edges.is_empty() || edges.len() > MAX_EDGES || edges.iter().any(|(a, b)| ![a.0, a.1, b.0, b.1].iter().all(|v| v.is_finite() && v.abs() < 1e9)) {
            return None;
        }
        // Split every edge where another crosses or touches it.
        let mut cuts: Vec<Vec<(f64, Pt)>> = edges.iter().map(|&(a, b)| vec![(0.0, a), (1.0, b)]).collect();
        for i in 0..edges.len() {
            for j in i + 1..edges.len() {
                for (t, u, p) in meets(edges[i], edges[j]) {
                    cuts[i].push((t, p));
                    cuts[j].push((u, p));
                }
            }
        }
        let mut pieces: BTreeMap<(Key, Key), (Pt, Pt)> = BTreeMap::new();
        for mut c in cuts {
            c.sort_by(|a, b| a.0.total_cmp(&b.0));
            for w in c.windows(2) {
                let (a, b) = (w[0].1, w[1].1);
                let (ka, kb) = (key(a), key(b));
                if ka != kb {
                    pieces.entry(if ka < kb { (ka, kb) } else { (kb, ka) }).or_insert((a, b));
                }
            }
        }
        // The classification evaluates every edge twice per piece and sampling distance: a path whose pieces would take
        // more than the budget is stored as it is.
        if pieces.len().saturating_mul(edges.len()).saturating_mul(2 * SAMPLE_OFFSETS.len() + 1) > WORK_BUDGET {
            return None;
        }
        // Keep the pieces with the shape on one side only, running with the shape on their left.
        let mut kept: Vec<(Pt, Pt)> = Vec::new();
        for (a, b) in pieces.into_values() {
            let d = sub(b, a);
            let len = dot(d, d).sqrt();
            let m = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
            // Another boundary within a few sampling distances of this piece (a hole or a gap narrower than that, so
            // that both samples can land on the far side of it) makes the samples meaningless, even when they agree:
            // the path stays as it is (CodeRabbit on #16189). Edges through the midpoint itself are the piece's own.
            let crowded = edges.iter().any(|&(p, q)| {
                let d = distance_to_edge(m, p, q);
                d > 1e-9 && d < 3.0 * SAMPLE_OFFSETS[0]
            });
            if crowded {
                return None;
            }
            let sides: Vec<(bool, bool)> = SAMPLE_OFFSETS
                .iter()
                .map(|eps| {
                    let n = (d.1 / len * eps, -d.0 / len * eps);
                    (inside(path, &polys, (m.0 + n.0, m.1 + n.1)), inside(path, &polys, (m.0 - n.0, m.1 - n.1)))
                })
                .collect();
            // Samples that disagree can't classify this boundary reliably (a hole narrower than the larger offset).
            if sides.windows(2).any(|w| w[0] != w[1]) {
                return None;
            }
            match sides[0] {
                (true, false) => kept.push((a, b)),
                (false, true) => kept.push((b, a)),
                _ => {}
            }
        }
        let loops = chain(&kept)?;
        if loops.is_empty() {
            return None;
        }
        let subpaths = loops
            .into_iter()
            .enumerate()
            .map(|(i, pts)| Subpath {
                closed: true,
                knots: pts.iter().map(|&(x, y)| Knot::corner(x, y)).collect(),
                op: if i == 0 { PathOp::Combine } else { PathOp::Join },
            })
            .collect();
        Some(Path { subpaths, ..path.clone() })
    }

    /// Where edges `a` and `b` meet: (parameter on `a`, parameter on `b`, point). A crossing at an edge's end uses that
    /// end's own point, so both edges split at the same spot; collinear edges meet at each other's ends.
    fn meets(a: (Pt, Pt), b: (Pt, Pt)) -> Vec<(f64, f64, Pt)> {
        let (r, s) = (sub(a.1, a.0), sub(b.1, b.0));
        let (rr, ss) = (dot(r, r), dot(s, s));
        let qp = sub(b.0, a.0);
        let rxs = cross(r, s);
        if rxs.abs() <= 1e-12 * rr.sqrt() * ss.sqrt() {
            if cross(qp, r).abs() > 1e-7 * rr.sqrt() {
                return Vec::new();
            }
            let mut out = Vec::new();
            for (u, p) in [(0.0, b.0), (1.0, b.1)] {
                let t = dot(sub(p, a.0), r) / rr;
                if t > T && t < 1.0 - T {
                    out.push((t, u, p));
                }
            }
            for (t, p) in [(0.0, a.0), (1.0, a.1)] {
                let u = dot(sub(p, b.0), s) / ss;
                if u > T && u < 1.0 - T {
                    out.push((t, u, p));
                }
            }
            return out;
        }
        let (t, u) = (cross(qp, s) / rxs, cross(qp, r) / rxs);
        if !(-T..=1.0 + T).contains(&t) || !(-T..=1.0 + T).contains(&u) {
            return Vec::new();
        }
        let p = if t <= T {
            a.0
        } else if t >= 1.0 - T {
            a.1
        } else if u <= T {
            b.0
        } else if u >= 1.0 - T {
            b.1
        } else {
            (a.0.0 + t * r.0, a.0.1 + t * r.1)
        };
        vec![(t.clamp(0.0, 1.0), u.clamp(0.0, 1.0), p)]
    }

    /// The distance from `p` to the segment `a`-`b`.
    fn distance_to_edge(p: Pt, a: Pt, b: Pt) -> f64 {
        let d = sub(b, a);
        let len2 = dot(d, d);
        let t = if len2 > 0.0 { (dot(sub(p, a), d) / len2).clamp(0.0, 1.0) } else { 0.0 };
        let c = (a.0 + d.0 * t, a.1 + d.1 * t);
        let e = sub(p, c);
        dot(e, e).sqrt()
    }

    /// Whether `p` is inside `path`, folding its components' operations as the renderer does (inversion aside).
    fn inside(path: &Path, polys: &[Vec<Pt>], p: Pt) -> bool {
        let mut acc = false;
        for c in path.components() {
            let w: i32 = polys[c.clone()].iter().map(|poly| winding(poly, p)).sum();
            let v = match path.fill_rule {
                FillRule::NonZero => w != 0,
                FillRule::EvenOdd => w & 1 != 0,
            };
            acc = match path.effective_op(c.start) {
                PathOp::Combine | PathOp::Join => acc | v,
                PathOp::Subtract => acc & !v,
                PathOp::Intersect => acc & v,
                PathOp::Exclude => acc ^ v,
            };
        }
        acc
    }

    fn winding(poly: &[Pt], p: Pt) -> i32 {
        let mut w = 0;
        for i in 0..poly.len() {
            let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
            let side = cross(sub(b, a), sub(p, a));
            if a.1 <= p.1 {
                if b.1 > p.1 && side > 0.0 {
                    w += 1;
                }
            } else if b.1 <= p.1 && side < 0.0 {
                w -= 1;
            }
        }
        w
    }

    /// Joins the directed edges into closed loops, turning furthest left where several leave one point so two outlines
    /// that touch at a corner stay two; points along a straight run are dropped. `None` if an edge leads nowhere.
    fn chain(edges: &[(Pt, Pt)]) -> Option<Vec<Vec<Pt>>> {
        let mut from: BTreeMap<Key, Vec<usize>> = BTreeMap::new();
        for (i, (a, _)) in edges.iter().enumerate() {
            from.entry(key(*a)).or_default().push(i);
        }
        let mut used = vec![false; edges.len()];
        let mut loops = Vec::new();
        for first in 0..edges.len() {
            if used[first] {
                continue;
            }
            let mut pts = vec![edges[first].0];
            let mut at = first;
            for _ in 0..=edges.len() {
                used[at] = true;
                let (a, b) = edges[at];
                let d_in = sub(b, a);
                let next = from
                    .get(&key(b))?
                    .iter()
                    .copied()
                    .filter(|&e| !used[e] || e == first)
                    .min_by(|&x, &y| turn(d_in, edges[x]).total_cmp(&turn(d_in, edges[y])))?;
                if next == first {
                    break;
                }
                pts.push(edges[next].0);
                at = next;
            }
            if key(edges[at].1) != key(edges[first].0) {
                return None;
            }
            let pts = straighten(pts);
            if pts.len() >= 3 {
                loops.push(pts);
            }
        }
        Some(loops)
    }

    /// The turn from direction `d_in` onto `e`, most negative furthest left (y down).
    fn turn(d_in: Pt, e: (Pt, Pt)) -> f64 {
        let d = sub(e.1, e.0);
        cross(d_in, d).atan2(dot(d_in, d))
    }

    /// `pts` without the points in the middle of a straight run.
    fn straighten(mut pts: Vec<Pt>) -> Vec<Pt> {
        loop {
            let n = pts.len();
            if n < 3 {
                return pts;
            }
            let Some(i) = (0..n).find(|&i| {
                let (p, q, r) = (pts[(i + n - 1) % n], pts[i], pts[(i + 1) % n]);
                let (u, v) = (sub(q, p), sub(r, q));
                cross(u, v).abs() <= 1e-9 * dot(u, u).sqrt() * dot(v, v).sqrt() && dot(u, v) > 0.0
            }) else {
                return pts;
            };
            pts.remove(i);
        }
    }
}

// ------------------------------------------------------------------ presets

/// Libraries the Preset Manager edits (patterns export as `.pat` with `pattern.export`). The dialog
/// offers Contours and Tools; the other kinds stay for scripts.
const PRESET_KINDS: [&str; 5] = ["contours", "tools", "brushes", "customShapes", "patterns"];

fn preset_names(s: &Session, kind: &str) -> Option<Vec<String>> {
    Some(match kind {
        "brushes" => s.tools.presets.iter().map(|b| b.name.clone()).collect(),
        "customShapes" => s.edit_state.custom_shapes.iter().map(|c| c.name.clone()).collect(),
        "patterns" => s.patterns.items.iter().map(|p| p.name.clone()).collect(),
        "contours" => crate::contour_lib_cmds::manager_names(s),
        "tools" => s.presets().tool_presets.iter().map(|t| t.name.clone()).collect(),
        _ => return None,
    })
}

fn preset_index(s: &Session, kind: &str, p: &Value) -> Result<usize> {
    let names = preset_names(s, kind).ok_or_else(|| bad("edit.presets.presetManager", format!("unknown preset kind `{kind}` ({})", PRESET_KINDS.join("|"))))?;
    if let Some(i) = p.get("index").and_then(Value::as_u64) {
        return if (i as usize) < names.len() { Ok(i as usize) } else { Err(bad("edit.presets.presetManager", format!("no preset {i}"))) };
    }
    let name = p.get("name").and_then(Value::as_str).ok_or_else(|| bad("edit.presets.presetManager", "give `index` or `name`"))?;
    names.iter().position(|n| n == name).ok_or_else(|| bad("edit.presets.presetManager", format!("no preset named `{name}`")))
}

pub(super) fn preset_manager(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "edit.presets.presetManager";
    let action = str_or(p, "action", "list");
    if action == "list" {
        let kinds: Vec<&str> = match p.get("kind").and_then(Value::as_str) {
            Some(k) => vec![k],
            None => PRESET_KINDS.to_vec(),
        };
        let mut out = serde_json::Map::new();
        for k in kinds {
            out.insert(k.to_string(), json!(preset_names(s, k).ok_or_else(|| bad(cmd, format!("unknown preset kind `{k}`")))?));
        }
        return Ok(Value::Object(out));
    }
    let kind = p.get("kind").and_then(Value::as_str).ok_or_else(|| bad(cmd, "missing `kind`"))?.to_string();
    let i = preset_index(s, &kind, p)?;
    match action {
        "rename" => {
            let new =
                p.get("newName").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty()).ok_or_else(|| bad(cmd, "missing `newName`"))?.to_string();
            match kind.as_str() {
                // Same rules as Brush Settings: no duplicate names (case-insensitive), the current
                // preset follows, a renamed built-in is the user's preset now (and persists as one).
                "brushes" => crate::brush_preset_cmds::preserve_selection(s, |s| crate::brush_preset_cmds::rename_at(s, i, &new, cmd))?,
                "patterns" => s.patterns.items[i].name = new,
                "contours" => crate::contour_lib_cmds::manager_rename(s, i, &new, cmd)?,
                "tools" => crate::presets::tools::manager_rename(s, i, &new, cmd)?,
                _ => s.edit_state.custom_shapes[i].name = new,
            }
        }
        "delete" => match kind.as_str() {
            "brushes" => crate::brush_preset_cmds::preserve_selection(s, |s| {
                std::sync::Arc::make_mut(&mut *s.tools.presets).remove(i);
                crate::preset_store::forget_deleted_preset(s);
            }),
            "patterns" => drop(s.patterns.items.remove(i)),
            "contours" => crate::contour_lib_cmds::manager_delete(s, i, cmd)?,
            "tools" => crate::presets::tools::manager_delete(s, i, cmd)?,
            _ => drop(s.edit_state.custom_shapes.remove(i)),
        },
        "move" => {
            let to = p.get("to").and_then(Value::as_u64).ok_or_else(|| bad(cmd, "missing `to`"))? as usize;
            match kind.as_str() {
                "brushes" => crate::brush_preset_cmds::preserve_selection(s, |s| crate::move_item(std::sync::Arc::make_mut(&mut *s.tools.presets), i, to)),
                "patterns" => crate::move_item(&mut s.patterns.items, i, to),
                "contours" => crate::contour_lib_cmds::manager_move(s, i, to, cmd).map(|_| Some(to))?,
                "tools" => crate::presets::tools::manager_move(s, i, to, cmd).map(|_| Some(to))?,
                _ => crate::move_item(&mut s.edit_state.custom_shapes, i, to),
            };
        }
        other => return Err(bad(cmd, format!("unknown action `{other}` (list|rename|delete|move)"))),
    }
    if kind == "brushes" {
        s.brush_presets_changed();
    }
    Ok(json!({kind.clone(): preset_names(s, &kind)}))
}

/// Exported preset file (`.pcpresets`, JSON).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PresetFile {
    pub format: String,
    pub version: u32,
    pub brushes: Vec<photocraft_paint::BrushPreset>,
    pub custom_shapes: Vec<CustomShape>,
    pub tool_presets: Vec<crate::presets::tools::ToolPreset>,
}

pub const PRESET_FORMAT: &str = "photocraft-presets";

#[cfg(test)]
#[path = "preset_manager_types_tests.rs"]
mod preset_manager_types_tests;

#[cfg(test)]
#[path = "define_custom_shape_name_tests.rs"]
mod define_custom_shape_name_tests;

#[cfg(test)]
#[path = "defined_shape_position_tests.rs"]
mod defined_shape_position_tests;

#[cfg(test)]
#[path = "define_custom_shape_combine_tests.rs"]
mod define_custom_shape_combine_tests;
