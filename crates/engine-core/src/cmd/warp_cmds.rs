//! Edit › Transform › Warp, Layer › Smart Objects › Warp and split warps.
//!
//! A warp is a [`Warp`] (preset style + bend/distortions, or a custom bicubic Bezier mesh)
//! defined over a source box in document space. Pixel layers are resampled once
//! (`photocraft_algo::warp`); smart objects store the warp in their source space and re-render
//! from the source, so editing a smart object's warp never degrades it.
//!
//! The split and grid commands edit a mesh: either one passed in (`"warp"`, returned edited —
//! what the Free Transform warp UI uses) or the active smart object's stored warp (a history step).

use photocraft_algo::transform::{Homography, Interp};
use photocraft_algo::warp::{Fold, Outline, warp_mesh_gray_checked, warp_mesh_surface_checked};
use photocraft_doc::{Document, Layer, LayerContent, LayerId, Locks, Rect};
use photocraft_geom::warp::{BezierMesh, Warp, WarpStyle};
use photocraft_raster::{Interrupt, Surface};
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::transform_cmds::Lift;
use crate::{EngineError, Result, Session};

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

fn has_layer(s: &Session) -> std::result::Result<(), String> {
    s.active().and_then(|d| d.active_layer).map(|_| ()).ok_or_else(|| "no active layer".into())
}

/// Whether other layers are linked to `targets`, the Background too. A box over other layers leaves a linked Background
/// out ([`crate::transform_cmds::box_targets`]), but Warp is refused for that link as for any other (#28320).
pub fn linked_to_others(doc: &Document, targets: &[LayerId]) -> bool {
    crate::layer_multi_cmds::move_targets(doc, targets).iter().any(|id| !targets.contains(id))
}

/// Edit › Transform › Warp takes one layer: not several (whatever their kind), not one that linked layers move with
/// (visible or not, locked or not, the Background too), and not a group or an artboard, the targets the menu greys
/// (#18500, #25370, #25371).
pub(crate) fn one_warp_target(s: &Session, cmd: &str, params: &Value) -> std::result::Result<(), String> {
    const ONE_LAYER: &str = "Warp works on one layer at a time: select a single layer";
    let st = s.active().ok_or("no active layer")?;
    let doc = &st.doc;
    let id = crate::commands::layer_param(s, params).map_err(|e| e.to_string())?;
    let layer = doc.layer(id).ok_or("no such layer")?;
    // The Smart Objects command edits only the active or named object, even
    // when other layers are selected or linked to it.
    if cmd == "layer.smartObjects.warp" {
        return match &layer.content {
            LayerContent::Smart(_) => Ok(()),
            _ => Err("the active layer is not a smart object".into()),
        };
    }
    // An isolated plane is one surface even when the host has linked partners.
    if crate::channel_transform::isolated_job(cmd, params) {
        return Ok(());
    }
    if layer.is_group() {
        return Err("Warp doesn't work on a group".into());
    }
    // A read-only availability query must see the selection dispatch would see
    // with an explicitly named layer active, including its linked partners.
    let targets = if Some(id) == st.active_layer {
        crate::transform_cmds::selection_targets(st)
    } else {
        let selected = crate::selected_in(doc, Some(id), st.selection());
        crate::transform_cmds::targets_of(doc, &selected, Some(id))
    };
    if targets.as_slice() != [id] {
        return Err(ONE_LAYER.into());
    }
    if linked_to_others(doc, &targets) {
        return Err(ONE_LAYER.into());
    }
    Ok(())
}

fn rect_f(r: Rect) -> [f64; 4] {
    [f64::from(r.x0), f64::from(r.y0), f64::from(r.x1), f64::from(r.y1)]
}

/// `p` through a projective map: a smart object's placement (affine, or Distort / Perspective).
fn hom_apply(h: &Homography, p: [f64; 2]) -> [f64; 2] {
    let (x, y) = h.apply(p[0], p[1]);
    [x, y]
}

/// The box a warp of `layer` starts from (Free Transform's frame).
/// For a warped smart object that is its (unwarped) source box, so re-warping replaces the warp
/// over the same frame.
pub fn warp_bounds(doc: &Document, layer: &Layer) -> Rect {
    if let LayerContent::Smart(sm) = &layer.content
        && let Some(w) = &sm.warp
    {
        let t = crate::smart_cmds::placement(sm);
        let c = [[w.bounds[0], w.bounds[1]], [w.bounds[2], w.bounds[1]], [w.bounds[2], w.bounds[3]], [w.bounds[0], w.bounds[3]]].map(|p| hom_apply(&t, p));
        let b = c.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])]);
        return Rect::new(b[0].round() as i32, b[1].round() as i32, b[2].round() as i32, b[3].round() as i32);
    }
    crate::transform_cmds::transform_bounds(doc, layer)
}

/// A smart object's stored warp expressed in document space (for editing), if it has one. Under a
/// placement that only scales and moves, a preset (Arc … Twist) stays that preset with its Bend,
/// H, V and orientation over the placed box (#12491), and a cylinder stays a cylinder with its
/// seven values in document space, so Warp mode shows their own handles and a commit stores the
/// style again. Under any other placement it is its mesh, a custom warp, like a stored custom one.
pub fn smart_warp_doc_space(layer: &Layer) -> Option<Warp> {
    let LayerContent::Smart(sm) = &layer.content else { return None };
    let w = sm.warp.as_ref()?;
    let t = crate::smart_cmds::placement(sm);
    let corners = [[w.bounds[0], w.bounds[1]], [w.bounds[2], w.bounds[1]], [w.bounds[2], w.bounds[3]], [w.bounds[0], w.bounds[3]]].map(|p| hom_apply(&t, p));
    let b = corners.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])]);
    if let Some(c) = cylinder_through(w, &t, b) {
        return Some(c);
    }
    if let Some(p) = preset_through(w, &t, b) {
        return Some(p);
    }
    let mesh = w.to_mesh(1, 1).map_points(|p| hom_apply(&t, p));
    Some(Warp::custom(mesh, b).with_corners(&w.corners))
}

/// The grid of `layer`'s stored warp with no edits, in document space: the patches [`smart_warp_doc_space`] shows (one
/// for a preset or a cylinder) over the warp's source box, carried through the placement as that carries them.
pub fn smart_flat_doc_space(layer: &Layer) -> Option<BezierMesh> {
    let LayerContent::Smart(sm) = &layer.content else { return None };
    let w = sm.warp.as_ref()?;
    let [x0, y0, x1, y1] = w.bounds;
    let one = || vec![0.0, 1.0];
    let (us, vs) = w.mesh.as_ref().filter(|m| m.is_valid()).map_or_else(|| (one(), one()), |m| (m.us.clone(), m.vs.clone()));
    let t = crate::smart_cmds::placement(sm);
    Some(BezierMesh::fit(&|s, v| [x0 + s * (x1 - x0), y0 + v * (y1 - y0)], us, vs).map_points(|p| hom_apply(&t, p)))
}

/// A stored preset warp `w` under a placement `h` that only scales and moves, over its placed box
/// `b`: the same style, Bend, H, V and orientation, as a preset is defined relative to its box
/// (#12491). `None` for Custom, None and Cylinder, and under any other placement.
fn preset_through(w: &Warp, h: &Homography, b: [f64; 4]) -> Option<Warp> {
    let m = h.0;
    let axis_aligned = m[8] != 0.0 && m[1] == 0.0 && m[3] == 0.0 && m[6] == 0.0 && m[7] == 0.0;
    let (sx, sy) = (m[0] / m[8], m[4] / m[8]);
    if matches!(w.style, WarpStyle::None | WarpStyle::Custom | WarpStyle::Cylinder) || !axis_aligned || !(sx > 0.0 && sy > 0.0) {
        return None;
    }
    // The arc family is defined by its box's aspect (it stays circular in pixels), so over an uneven
    // scale the preset would be a different shape from the stored one drawn through the placement.
    let arc_family = matches!(
        w.style,
        WarpStyle::Arc | WarpStyle::Arch | WarpStyle::Bulge | WarpStyle::ArcLower | WarpStyle::ArcUpper | WarpStyle::ShellLower | WarpStyle::ShellUpper
    );
    if arc_family && (sx - sy).abs() > 1e-9 * sx.max(sy) {
        return None;
    }
    Some(Warp { bounds: b, mesh: None, values: Vec::new(), ..w.clone() })
}

/// The stored warp of the smart object `layer` as Warp mode edits it: over an upright document box, sending each
/// document point where the picture shows it. Under an upright placement that is [`smart_warp_doc_space`]. Under a
/// rotated, flipped, skewed or distorted one that mesh lies along the turned object, and over its upright box it would
/// turn the picture a second time (#27072), so the warp is fitted over the placed contents' box instead: the reverse of
/// what a commit stores ([`placed_warp`]). An even grid of up to 5 x 5 patches comes back as it was left ([`even_grid`]);
/// any other as a finer grid that gives the same picture.
pub fn smart_warp_to_edit(doc: &Document, layer: &Layer) -> Option<Warp> {
    // Nothing here can cancel it.
    smart_warp_to_edit_in(doc, layer, &crate::jobs::JobCtx::new()).ok().flatten()
}

/// [`smart_warp_to_edit`] for a job: it asks `ctx` whether to stop between its steps, the source read, the box, each
/// candidate grid and the fit, and ends with [`EngineError::Cancelled`] once the job is cancelled.
fn smart_warp_to_edit_in(doc: &Document, layer: &Layer, ctx: &crate::jobs::JobCtx) -> Result<Option<Warp>> {
    let Some(shown) = smart_warp_doc_space(layer) else { return Ok(None) };
    let LayerContent::Smart(sm) = &layer.content else { return Ok(None) };
    let place = crate::smart_cmds::placement(sm);
    if keeps_upright(&place) {
        return Ok(Some(shown));
    }
    let Some(w) = sm.warp.as_ref() else { return Ok(None) };
    let read = || -> Result<Option<Warp>> {
        let Some(inv) = place.inverse() else { return Ok(None) };
        ctx.check()?;
        // In the units the placement and the stored warp are in (#27064).
        let c = crate::smart_cmds::placement_box(doc, sm).unwrap_or(w.bounds);
        let b = hull(box_corners(c).map(|p| hom_apply(&place, p)));
        // Else whole pixels, as the box a first warp opens on.
        let solved = match warped_box(w.bounds, &place, &inv, b) {
            Ok(solved) => Some(solved),
            // Rendered only where it can tell: a box no commit stored, as after a later transform, isn't this one either.
            Err(NoBox::Untold) => {
                ctx.check()?;
                opening_box(doc, sm, &inv)
            }
            Err(NoBox::Unstored) => None,
        };
        let b = solved.unwrap_or([(b[0] + 1e-6).floor(), (b[1] + 1e-6).floor(), (b[2] - 1e-6).ceil(), (b[3] - 1e-6).ceil()]);
        if w.is_identity() {
            // A flat warp keeps its own lines, which nothing in the picture shows.
            let one = || vec![0.0, 1.0];
            let (us, vs) = w.mesh.as_ref().map_or_else(|| (one(), one()), |m| (m.us.clone(), m.vs.clone()));
            return Ok(Some(Warp::custom(BezierMesh::fit(&|s, v| [b[0] + s * (b[2] - b[0]), b[1] + v * (b[3] - b[1])], us, vs), b)));
        }
        let grid = match even_grid(w, &place, c, b, ctx)? {
            Some(grid) => Some(grid),
            None => {
                ctx.check()?;
                fit_through(w, &inv, &place, b, &Homography::IDENTITY)
            }
        };
        Ok(grid.map(|grid| {
            let corners = corners_through(w, &place, b);
            let corners = grid.mesh.as_ref().map_or_else(Vec::new, |m| on_grid_lines(m, &corners));
            grid.with_corners(&corners)
        }))
    };
    Ok(Some(read()?.unwrap_or(shown)))
}

/// The grid of `shown`, what [`smart_warp_to_edit`] gives for `layer`, with no edits: where the placement carries the
/// source box's grid ([`smart_flat_doc_space`]), or over its upright box when it was fitted there.
pub fn smart_flat_to_edit(layer: &Layer, shown: &Warp) -> Option<BezierMesh> {
    if smart_warp_doc_space(layer).as_ref() == Some(shown) {
        return smart_flat_doc_space(layer);
    }
    let (b, m) = (shown.bounds, shown.mesh.as_ref()?);
    Some(BezierMesh::fit(&|s, v| [b[0] + s * (b[2] - b[0]), b[1] + v * (b[3] - b[1])], m.us.clone(), m.vs.clone()))
}

/// The coarsest evenly split grid (up to 5 x 5 patches) over the document box `b` that puts the contents, the source
/// box `c` placed by `place`, where the stored warp `w` does, within [`EVEN_GRID_TOLERANCE`]. Only the contents count:
/// past them the stored warp says nothing about the grid it was made from, and the grid's corners lie there under a
/// rotated placement. `None` when no such grid does; an error when `ctx` is cancelled meanwhile.
fn even_grid(w: &Warp, place: &Homography, c: [f64; 4], b: [f64; 4], ctx: &crate::jobs::JobCtx) -> Result<Option<Warp>> {
    const SAMPLES: u32 = 32;
    let (bw, bh) = (b[2] - b[0], b[3] - b[1]);
    if !(bw > 0.0 && bh > 0.0) {
        return Ok(None);
    }
    let step = |i: u32| f64::from(i) / f64::from(SAMPLES);
    let sample = |p: [f64; 2]| {
        let (at, to) = (hom_apply(place, p), w.map(p[0], p[1]));
        ([(at[0] - b[0]) / bw, (at[1] - b[1]) / bh], hom_apply(place, [to.0, to.1]))
    };
    // Transparent corners of the contents lie past a box that opened on their pixels: no grid reaches them.
    let reached = |(at, _): &([f64; 2], [f64; 2])| at.iter().all(|v| (0.0..=1.0).contains(v));
    let samples: Vec<([f64; 2], [f64; 2])> = (0..=SAMPLES)
        .flat_map(|j| (0..=SAMPLES).map(move |i| [c[0] + step(i) * (c[2] - c[0]), c[1] + step(j) * (c[3] - c[1])]))
        .map(sample)
        .filter(reached)
        .collect();
    // A narrow patch of the stored warp can fall between those points, so a grid is also checked inside each patch.
    let own: Vec<([f64; 2], [f64; 2])> = w.mesh.as_ref().map_or_else(Vec::new, |m| {
        let (s, across, down) = (w.bounds, patch_quarters(&m.us), patch_quarters(&m.vs));
        down.iter()
            .flat_map(|&v| across.iter().map(move |&u| [s[0] + u * (s[2] - s[0]), s[1] + v * (s[3] - s[1])]))
            .filter(|p| p[0] >= c[0] && p[0] <= c[2] && p[1] >= c[1] && p[1] <= c[3])
            .map(sample)
            .filter(reached)
            .collect()
    });
    let mut grids: Vec<(usize, usize)> = (1..=5).flat_map(|rows| (1..=5).map(move |cols| (cols, rows))).collect();
    grids.sort_by_key(|&(cols, rows)| (cols * rows, cols.abs_diff(rows)));
    for (cols, rows) in grids {
        ctx.check()?;
        let Some(mesh) = BezierMesh::identity(b, cols, rows).fitted_to(&samples) else { continue };
        let near = |&(at, to): &([f64; 2], [f64; 2])| {
            let got = mesh.eval(at[0], at[1]);
            (got[0] - to[0]).hypot(got[1] - to[1]) <= EVEN_GRID_TOLERANCE
        };
        if samples.iter().chain(&own).all(near) {
            return Ok(Some(Warp::custom(mesh, b)));
        }
    }
    Ok(None)
}

/// Points inside each patch between the knots `k`: at its quarters.
fn patch_quarters(k: &[f64]) -> Vec<f64> {
    k.windows(2).flat_map(|c| [0.25, 0.5, 0.75].map(|q| c[0] + q * (c[1] - c[0]))).collect()
}

/// Why [`warped_box`] gives no box.
#[derive(Debug, PartialEq)]
enum NoBox {
    /// The lines don't tell which: under a rotation by exactly 45 degrees different boxes have the same stored box.
    Untold,
    /// No upright box was stored as this one, as after a later transform of the object.
    Unstored,
}

/// The document box whose image in source space a commit stored as the warp's box `sb`; `near` is a
/// box about there. Each side of `sb` goes through one corner of that image, so in the document each corner of the box
/// lies on a side of `sb` placed by `place` (inverse `inv`): four lines for four sides. The corners are those of the
/// image of `near`. Under a perspective a smaller box can have others: when `near`'s give no box that was stored as
/// `sb`, the first of all choices, counted up from the top side's corner 0, that does is taken.
fn warped_box(sb: [f64; 4], place: &Homography, inv: &Homography, near: [f64; 4]) -> std::result::Result<[f64; 4], NoBox> {
    let image = box_corners(near).map(|p| hom_apply(inv, p));
    // Top, right, bottom, left: the coordinate of the image it bounds, and whether from above.
    let corners = [(1, false), (0, true), (1, true), (0, false)].map(|(axis, most)| {
        let sign = if most { -1.0 } else { 1.0 };
        (0..4).min_by(|&i, &j| (sign * image[i][axis]).total_cmp(&(sign * image[j][axis]))).unwrap_or(0)
    });
    match box_through(corners, sb, place, inv) {
        Err(NoBox::Unstored) => {
            let mut choices = (0..256usize).map(|n| [n >> 6, (n >> 4) & 3, (n >> 2) & 3, n & 3]);
            choices.find_map(|c| box_through(c, sb, place, inv).ok()).ok_or(NoBox::Unstored)
        }
        told => told,
    }
}

/// [`warped_box`] when the top, right, bottom and left side of `sb` go through these `corners` of the box's image.
fn box_through(corners: [usize; 4], sb: [f64; 4], place: &Homography, inv: &Homography) -> std::result::Result<[f64; 4], NoBox> {
    let sides = box_corners(sb).map(|p| hom_apply(place, p));
    let mut rows = [[0.0f64; 5]; 4];
    for (k, corner) in corners.into_iter().enumerate() {
        let (p, q) = (sides[k], sides[(k + 1) % 4]);
        let len = (q[0] - p[0]).hypot(q[1] - p[1]);
        let normal = [(q[1] - p[1]) / len, (p[0] - q[0]) / len];
        // Corner 0 is (x0, y0), then clockwise.
        let (x, y) = ([0, 2, 2, 0][corner], [1, 1, 3, 3][corner]);
        rows[k][x] = normal[0];
        rows[k][y] = normal[1];
        rows[k][4] = normal[0] * p[0] + normal[1] * p[1];
    }
    for col in 0..4 {
        let pivot = (col..4).max_by(|&i, &j| rows[i][col].abs().total_cmp(&rows[j][col].abs())).ok_or(NoBox::Untold)?;
        rows.swap(col, pivot);
        let lead = rows[col];
        if lead[col].is_nan() || lead[col].abs() < 1e-6 {
            return Err(NoBox::Untold);
        }
        for (_, row) in rows.iter_mut().enumerate().filter(|(i, _)| *i != col) {
            let f = row[col] / lead[col];
            for (v, l) in row.iter_mut().zip(lead) {
                *v -= f * l;
            }
        }
    }
    // Boxes are mostly on whole pixels: take the rounding noise off those, and leave a fractional box as it is.
    let b: [f64; 4] = std::array::from_fn(|i| {
        let side = rows[i][4] / rows[i][i];
        if (side - side.round()).abs() <= box_noise(side) { side.round() } else { side }
    });
    (b[2] > b[0] && b[3] > b[1] && is_stored_as(b, inv, sb)).then_some(b).ok_or(NoBox::Unstored)
}

/// The box of the placed picture without its warp, which a first warp opens on, when a commit on it stored the warp of
/// `sm`. It tells which box it was where [`warped_box`] can't. Warp mode opens a smart object on its pixels without
/// the smart filters, which can spread them (a blur), so the box is theirs: the render stops below the filters, which
/// also keeps it to the placed stage (no filter is run).
fn opening_box(doc: &Document, sm: &photocraft_doc::SmartObject, inv: &Homography) -> Option<[f64; 4]> {
    let mut flat = sm.clone();
    let sb = flat.warp.take()?.bounds;
    let r = crate::smart_cmds::render_below_filter(doc, &flat, 0).ok()??.content_bounds();
    let b = [r.x0, r.y0, r.x1, r.y1].map(f64::from);
    (!r.is_empty() && is_stored_as(b, inv, sb)).then_some(b)
}

/// Whether a commit on the document box `b` stores the source box `sb`, under a placement with the inverse `inv`.
fn is_stored_as(b: [f64; 4], inv: &Homography, sb: [f64; 4]) -> bool {
    let stored = hull(box_corners(b).map(|p| hom_apply(inv, p)));
    let tol = box_noise(sb.iter().fold(0.0f64, |a, v| a.max(v.abs())));
    stored.iter().zip(sb).all(|(s, t)| (s - t).abs() <= tol)
}

/// The rounding noise of a box side at `v`. Capped, so that far from the origin a fraction of a pixel stays one.
fn box_noise(v: f64) -> f64 {
    (1e-6 * (1.0 + v.abs())).min(1e-3)
}

fn box_corners(b: [f64; 4]) -> [[f64; 2]; 4] {
    [[b[0], b[1]], [b[2], b[1]], [b[2], b[3]], [b[0], b[3]]]
}

fn hull(points: [[f64; 2]; 4]) -> [f64; 4] {
    points.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])])
}

/// The corner points of `w` as knots over the box `to`, where the placement `h` puts them.
fn corners_through(w: &Warp, h: &Homography, to: [f64; 4]) -> Vec<[f64; 2]> {
    let b = w.bounds;
    let place = |&[u, v]: &[f64; 2]| {
        let p = hom_apply(h, [b[0] + u * (b[2] - b[0]), b[1] + v * (b[3] - b[1])]);
        [(p[0] - to[0]) / (to[2] - to[0]), (p[1] - to[1]) / (to[3] - to[1])]
    };
    w.corners.iter().map(place).filter(|at| at.iter().all(|v| v.is_finite())).collect()
}

/// Those of `corners` that lie on lines of `mesh` up to rounding, at exactly its knots.
fn on_grid_lines(mesh: &BezierMesh, corners: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let knot = |knots: &[f64], at: f64| knots.iter().copied().find(|k| (k - at).abs() <= 1e-6);
    corners.iter().filter_map(|&[u, v]| Some([knot(&mesh.us, u)?, knot(&mesh.vs, v)?])).collect()
}

/// Whether the placement `h` only scales and moves, without a flip: an upright box then stays one, corner for corner.
fn keeps_upright(h: &Homography) -> bool {
    let m = h.0;
    let small = |v: f64| v.abs() <= 1e-9 * (m[0].abs() + m[4].abs());
    m[8] != 0.0 && small(m[1]) && small(m[3]) && m[6] == 0.0 && m[7] == 0.0 && m[0] / m[8] > 0.0 && m[4] / m[8] > 0.0
}

/// Parses the warp params: a full `"warp"` object, or `"style"` (+ `"bend"`, `"hDistort"`,
/// `"vDistort"`, `"vertical"`; `"values"` for a cylinder), `"mesh"` and `"grid"` over `rect`.
pub fn warp_from_params(cmd: &str, p: &Value, rect: [f64; 4]) -> Result<Warp> {
    if let Some(w) = p.get("warp") {
        let mut w: Warp = serde_json::from_value(w.clone()).map_err(|e| bad(cmd, format!("bad `warp`: {e}")))?;
        // A cylinder is its values: the mesh is rebuilt from them, whatever was passed.
        if w.style == WarpStyle::Cylinder {
            if w.vertical || w.h_distort != 0.0 || w.v_distort != 0.0 {
                return Err(bad(cmd, CYLINDER_SHAPE));
            }
            w = Warp::cylinder(&w.values, w.bounds).ok_or_else(|| bad(cmd, CYLINDER_VALUES))?;
        }
        if w.mesh.as_ref().is_some_and(|m| !m.is_valid()) {
            return Err(bad(cmd, "malformed warp mesh"));
        }
        return Ok(w);
    }
    let num = |k: &str, d: f64| p.get(k).and_then(Value::as_f64).unwrap_or(d);
    let style = match p.get("style").and_then(Value::as_str) {
        Some(st) => WarpStyle::parse(st).ok_or_else(|| bad(cmd, format!("unknown warp style \"{st}\"")))?,
        None if p.get("mesh").is_some() || p.get("grid").is_some() => WarpStyle::Custom,
        None => return Err(bad(cmd, "pass `style` (arc, flag, …, custom), `mesh` or `warp`")),
    };
    let mut w = Warp::preset(style, num("bend", 50.0), rect);
    w.h_distort = num("hDistort", 0.0);
    w.v_distort = num("vDistort", 0.0);
    w.vertical = p.get("vertical").and_then(Value::as_bool).unwrap_or(false);
    if style == WarpStyle::Cylinder {
        if w.vertical || w.h_distort != 0.0 || w.v_distort != 0.0 {
            return Err(bad(cmd, CYLINDER_SHAPE));
        }
        let values: Option<Vec<f64>> = p.get("values").and_then(Value::as_array).and_then(|a| a.iter().map(Value::as_f64).collect());
        return values.and_then(|v| Warp::cylinder(&v, rect)).ok_or_else(|| bad(cmd, CYLINDER_VALUES));
    }
    if style == WarpStyle::Custom {
        let mesh = match p.get("mesh") {
            Some(m) => {
                let m: BezierMesh = serde_json::from_value(m.clone()).map_err(|e| bad(cmd, format!("bad `mesh`: {e}")))?;
                if !m.is_valid() {
                    return Err(bad(cmd, "malformed mesh (need (3·cols+1)×(3·rows+1) points and knots 0..1)"));
                }
                m
            }
            None => {
                let g = p.get("grid").and_then(Value::as_array);
                let at = |i: usize| g.and_then(|a| a.get(i)).and_then(Value::as_u64).unwrap_or(1) as usize;
                BezierMesh::identity(rect, at(0), at(1))
            }
        };
        w.mesh = Some(mesh);
    }
    Ok(w)
}

const CYLINDER_VALUES: &str =
    "a cylinder needs `values`: seven numbers [left, bottom, right, top, top depth, bottom depth, wrap 0..1], the right silhouette right of the left one";
const CYLINDER_TOO_FAR: &str = "the cylinder reaches too far past the type to draw: its values are well-formed, but one lies beyond the renderer's limit";
const CYLINDER_SHAPE: &str = "a cylinder is horizontal, with no hDistort or vDistort";

/// The cylinder `w` carried through `h` over the box `b` (its warp box's image), when `h` only
/// scales and moves: the silhouettes and edges map, and the ellipses' depth, in units of the half
/// axis, follows the change of aspect. `None` for any other map (rotated, skewed, flipped, in
/// perspective), or when `w` is not a cylinder: the mesh is the only way to carry it then.
fn cylinder_through(w: &Warp, h: &Homography, b: [f64; 4]) -> Option<Warp> {
    let m = h.0;
    let axis_aligned = m[8] != 0.0 && m[1] == 0.0 && m[3] == 0.0 && m[6] == 0.0 && m[7] == 0.0;
    let (sx, sy) = (m[0] / m[8], m[4] / m[8]);
    if w.style != WarpStyle::Cylinder || !axis_aligned || !(sx > 0.0 && sy > 0.0) {
        return None;
    }
    let v: [f64; 7] = w.values.as_slice().try_into().ok()?;
    let (x, y) = (|v: f64| sx * v + m[2] / m[8], |v: f64| sy * v + m[5] / m[8]);
    let k = sy / sx;
    Warp::cylinder(&[x(v[0]), y(v[1]), x(v[2]), y(v[3]), v[4] * k, v[5] * k, v[6]], b)
}

/// A document-space cylinder `w` stored on a smart object, whose placement's inverse is `inv` and
/// whose warp box `w.bounds` lands on `sb` in source space. A placement that only scales and
/// moves keeps it a cylinder (written to PSD as one, [`cylinder_through`]). Otherwise (rotated,
/// skewed, flipped, in perspective) it becomes its mesh, a custom warp.
pub(crate) fn cylinder_in_source(w: &Warp, inv: &Homography, sb: [f64; 4]) -> Option<Warp> {
    if let Some(c) = cylinder_through(w, inv, sb) {
        return Some(c);
    }
    let mesh = w.to_mesh(1, 1).map_points(|p| hom_apply(inv, p));
    Some(Warp::custom(mesh, sb))
}

/// Whether `w` is exactly what Warp mode shows for `layer`'s stored cylinder ([`smart_warp_doc_space`]), so committing
/// it untouched changes nothing: the same cylinder over the same box, or its mesh (what a rotated placement shows, and
/// what Warp mode showed before it had a cylinder editor); stored as a custom warp instead, the cylinder would be lost,
/// as a PSD keeps it only as `warpCylinder` (#4112). Cheap: it reads neither the source nor fits a grid.
fn is_stored_cylinder(layer: &Layer, w: &Warp) -> bool {
    let LayerContent::Smart(sm) = &layer.content else { return false };
    sm.warp.as_ref().is_some_and(|stored| stored.style == WarpStyle::Cylinder) && smart_warp_doc_space(layer).is_some_and(|shown| same_warp(&shown, w))
}

/// Whether Warp mode shows `layer`'s stored warp as a fit ([`smart_warp_to_edit`]): a smart object with one under a
/// placement that isn't upright. Comparing with it reads the source and fits grids, so it is done where it can be
/// cancelled ([`is_stored_fit`]).
fn is_fitted_for_editing(layer: &Layer) -> bool {
    let LayerContent::Smart(sm) = &layer.content else { return false };
    sm.warp.is_some() && !keeps_upright(&crate::smart_cmds::placement(sm))
}

/// Whether `w` is exactly the mesh fitted for editing the stored warp of `layer` in `doc` ([`smart_warp_to_edit`]),
/// which stored again would replace the warp with a fit of its fit (#27072). `Err` once `ctx` is cancelled.
fn is_stored_fit(doc: &Document, id: LayerId, w: &Warp, ctx: &crate::jobs::JobCtx) -> Result<bool> {
    let Some(layer) = doc.layer(id).filter(|l| is_fitted_for_editing(l)) else { return Ok(false) };
    Ok(smart_warp_to_edit_in(doc, layer, ctx)?.is_some_and(|shown| same_warp(&shown, w)))
}

/// Whether `w` is the warp `shown`, a cylinder or a mesh, up to rounding.
fn same_warp(shown: &Warp, w: &Warp) -> bool {
    let Some(o) = shown.mesh.as_ref() else { return false };
    // Far below any edit, wherever the object lies; past it only the rounding of large coordinates.
    let tol = 1e-6 + 1e-12 * o.points.iter().flatten().chain(&shown.bounds).fold(0.0f64, |a, v| a.max(v.abs()));
    let near = |a: &[f64], b: &[f64]| a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() <= tol);
    // A cylinder's depths and wrap are dimensionless: at a large document offset the coordinate
    // tolerance would pass off a change of wrap as none.
    let near_values =
        |a: &[f64], b: &[f64]| a.len() == b.len() && a.iter().zip(b).enumerate().all(|(i, (x, y))| (x - y).abs() <= if i < 4 { tol } else { 1e-9 });
    match (w.style, w.mesh.as_ref()) {
        (WarpStyle::Cylinder, _) => shown.style == WarpStyle::Cylinder && near(&shown.bounds, &w.bounds) && near_values(&shown.values, &w.values),
        (WarpStyle::Custom, Some(m)) => {
            // A point made a corner moves nothing, but is an edit; the order they were made in is none.
            let corners = shown.corners.len() == w.corners.len() && shown.corners.iter().all(|c| w.corners.contains(c));
            corners && o.us == m.us && o.vs == m.vs && near(&shown.bounds, &w.bounds) && near(o.points.as_flattened(), m.points.as_flattened())
        }
        _ => false,
    }
}

/// A Background warped whole is turned into a normal layer by the caller first
/// ([`crate::extra_cmds::background_to_layer`]).
/// `Err(Cancelled)` once `ctl` is cancelled: between the steps of a warp that don't check it.
fn cancelled(ctl: &Interrupt) -> Result<()> {
    if ctl.cancelled() { Err(EngineError::Cancelled) } else { Ok(()) }
}

/// Warp a whole layer, carrying its linked masks without the isolated-channel area cap.
/// `ctl` reports progress and cancels (`Err(Cancelled)`, the layer left half-done for the caller
/// to discard). `outline` is how a pixel layer's warped edge meets the transparency.
#[allow(clippy::too_many_arguments)]
fn warp_layer(
    lift: Option<Lift<'_>>,
    group: Locks,
    l: &mut Layer,
    w: &Warp,
    rect: Rect,
    (interp, outline): (Interp, Outline),
    frames: Option<&Frames>,
    ctl: &Interrupt,
) -> Result<()> {
    cancelled(ctl)?;
    let result = warp_layer_inner(lift, group, l, w, rect, (interp, outline), frames, ctl);
    cancelled(ctl)?;
    result
}

/// The errors [`warp_layer_inner`] gives for `l` and the layers under it, in its order, for the ones that depend on
/// the layer alone: a lock (`locks` as [`crate::transform_cmds::transform_locks`] gives them, `selected` where a
/// selection limits `l` itself) and a generative layer. Nothing is changed.
fn refuse_locked_or_generative(locks: Locks, l: &Layer, selected: bool) -> Result<()> {
    if crate::transform_cmds::locks_refuse(locks, l, selected) {
        return Err(EngineError::Other(format!("layer \"{}\" is locked", l.name)));
    }
    match &l.content {
        LayerContent::Group(g) => g.children.iter().try_for_each(|c| refuse_locked_or_generative(c.locks.union(locks), c, false)),
        LayerContent::Raster(_) if l.generative.is_some() => Err(EngineError::Other(crate::generative_cmds::PAINT_REFUSAL.into())),
        _ => Ok(()),
    }
}

#[allow(clippy::too_many_arguments)]
fn warp_layer_inner(
    lift: Option<Lift<'_>>,
    group: Locks,
    l: &mut Layer,
    w: &Warp,
    rect: Rect,
    (interp, outline): (Interp, Outline),
    frames: Option<&Frames>,
    ctl: &Interrupt,
) -> Result<()> {
    let locks = crate::transform_cmds::transform_locks(l, group, lift.is_some_and(|lift| lift.fill.is_some()));
    if crate::transform_cmds::locks_refuse(locks, l, lift.is_some()) {
        return Err(EngineError::Other(format!("layer \"{}\" is locked", l.name)));
    }
    // The layer's own pixels decide the kernel (#17577); a group passes the choice on to each child.
    let interp = l.surface().map_or(interp, |s| photocraft_algo::warp::warp_interp(interp, s.format()));
    let map = |x: f64, y: f64| w.map(x, y);
    // A selection limits the linked mask exactly as it limits the pixels (#4175, as Free Transform
    // and Perspective Warp do, #3083); a layer that moves whole takes its whole mask along.
    let mask_sel = lift.filter(|_| !crate::transform_cmds::moves_whole(l)).map(|lift| lift.sel);
    // The masks (and so a fill's frame) move, but a fill layer's cached render isn't warped:
    // drop it, the fill re-renders from its model.
    l.fill_cache = None;
    match &mut l.content {
        LayerContent::Group(g) => {
            for c in g.children.iter_mut() {
                warp_layer(None, locks, c, w, rect, (interp, outline), frames, ctl)?;
            }
        }
        LayerContent::Text(_) => return Err(EngineError::Other("Warp needs rasterized type (or use Type › Warp Text)".into())),
        // The path is warped and the shape stays a shape (#3009).
        LayerContent::Shape(sh) => crate::vector_cmds::map_shape(sh, None, Some(w))?,
        LayerContent::Smart(sm) => {
            // Store in source space: undo the placement (affine, or Distort / Perspective) around the warp.
            let place = crate::smart_cmds::placement(sm);
            let inv = place.inverse().ok_or_else(|| EngineError::Other("the smart object's transform is degenerate".into()))?;
            let corners =
                [[w.bounds[0], w.bounds[1]], [w.bounds[2], w.bounds[1]], [w.bounds[2], w.bounds[3]], [w.bounds[0], w.bounds[3]]].map(|p| hom_apply(&inv, p));
            let sb = corners.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])]);
            // Whether the warp box maps onto the axis-aligned box `sb` corner for corner: then
            // `sb` is the box the warp is stored over. A rotated, flipped or distorted placement isn't.
            let tol = 1e-6 * (1.0 + sb.iter().fold(0.0f64, |a, v| a.max(v.abs())));
            let box_corners = [[sb[0], sb[1]], [sb[2], sb[1]], [sb[2], sb[3]], [sb[0], sb[3]]];
            let upright = corners.iter().zip(box_corners).all(|(c, e)| (c[0] - e[0]).abs() <= tol && (c[1] - e[1]).abs() <= tol);
            let src_warp = match w.style {
                WarpStyle::None => None,
                WarpStyle::Custom => {
                    let mesh = w.to_mesh(1, 1).map_points(|p| hom_apply(&inv, p));
                    // A `mesh` parameter's knots span the contents, not the warp box's image (#4113).
                    match frames.and_then(|f| f.get(&l.id)).and_then(|&c| content_frame_warp(&mesh, c, sb)) {
                        Some(cw) => Some(cw),
                        None if !upright => Some(placed_warp(w, &place, &inv, sb).unwrap_or_else(|| Warp::custom(mesh, sb).with_corners(&w.corners))),
                        None => Some(Warp::custom(mesh, sb).with_corners(&w.corners)),
                    }
                }
                WarpStyle::Cylinder if !upright => placed_warp(w, &place, &inv, sb).or_else(|| cylinder_in_source(w, &inv, sb)),
                WarpStyle::Cylinder => cylinder_in_source(w, &inv, sb),
                _ => Some(Warp { bounds: sb, mesh: None, ..w.clone() }),
            };
            sm.warp = src_warp.filter(|w| !w.is_identity());
            // Fallback appearance for sources that can't be re-rendered.
            if let Some(c) = &mut sm.cache {
                *c = warp_mesh_surface_checked(c, rect, &map, Fold::IN_PLACE, interp, Outline::Antialiased, ctl)?.ok_or(EngineError::Cancelled)?;
            }
            if let Some(m) = &mut sm.filter_mask {
                m.surface = warp_mesh_gray_checked(&m.surface, &map, Fold::IN_PLACE, interp, ctl)?.ok_or(EngineError::Cancelled)?;
            }
        }
        // Only the shown pixels would warp, and they must stay one of the layer's variations.
        LayerContent::Raster(_) if l.generative.is_some() => return Err(EngineError::Other(crate::generative_cmds::PAINT_REFUSAL.into())),
        _ => {
            if let Some(surf) = l.surface_mut() {
                // The hard outline is measured on 8 and 16 bit RGB; 32 bit and other modes keep
                // the antialiased one.
                let fmt = surf.format();
                let measured = fmt.mode == photocraft_color::ColorMode::Rgb && fmt.sample != photocraft_color::SampleType::F32;
                let outline = if measured { outline } else { Outline::Antialiased };
                *surf = match lift {
                    Some(lift) => {
                        let (lifted, mut rest) = lift.split(surf)?;
                        let moved = warp_mesh_surface_checked(&lifted, rect, &map, Fold::IN_PLACE, interp, outline, ctl)?.ok_or(EngineError::Cancelled)?;
                        cancelled(ctl)?;
                        crate::transform_cmds::composite_over_checked(&mut rest, &moved, ctl)?;
                        rest.prune();
                        rest
                    }
                    None => {
                        // Content outside the warp box stays where it is.
                        let warped = warp_mesh_surface_checked(surf, rect, &map, Fold::IN_PLACE, interp, outline, ctl)?.ok_or(EngineError::Cancelled)?;
                        cancelled(ctl)?;
                        // Tiles are shared, so a surface that has alpha already costs nothing to copy.
                        let mut rest = if fmt.alpha { surf.clone() } else { surf.try_convert(photocraft_color::PixelFormat::new(fmt.mode, fmt.sample, true))? };
                        crate::pixels::try_clear_surface(&mut rest, rect, None)?;
                        if rest.content_bounds().is_empty() {
                            // The box held all of the layer: the warp is the whole result.
                            warped
                        } else {
                            cancelled(ctl)?;
                            crate::transform_cmds::composite_over_checked(&mut rest, &warped, ctl)?;
                            rest.prune();
                            rest
                        }
                    }
                };
            }
        }
    }
    if let Some(m) = l.mask.as_mut()
        && m.linked
    {
        // The mask follows the pixels, the part on top of a fold included.
        let whole = |m: &Surface| warp_mesh_gray_checked(m, &map, Fold::IN_PLACE, interp, ctl)?.ok_or(EngineError::Cancelled);
        m.surface = match mask_sel {
            // Use the selection directly when its frame fits the warp box. An explicit
            // smaller box still needs the clipped coverage built by `warp_scalar`.
            Some(sel) if sel.content_bounds().intersect(&rect) == sel.content_bounds() => crate::transform_cmds::move_gray_selected_with(
                &m.surface,
                sel,
                &|lifted, src| warp_mesh_surface_checked(lifted, src, &map, Fold::IN_PLACE, interp, Outline::Antialiased, ctl)?.ok_or(EngineError::Cancelled),
                &whole,
                ctl,
            )?,
            Some(sel) => warp_scalar(&m.surface, Some(sel), rect, w, interp, None, ctl)?,
            // Whole-layer transforms carry the complete linked mask, whose content can
            // extend beyond the layer's pixel bounds (or the explicit warp frame). The
            // scalar-channel working-area cap must not reject an ordinary layer warp.
            None => whole(&m.surface)?,
        };
    }
    if let Some(vm) = l.vector_mask.as_mut()
        && vm.linked
    {
        vm.path = crate::vector_cmds::map_path(&vm.path, None, Some(w))?;
    }
    Ok(())
}

/// Contents boxes of the smart objects under a warped layer, in their placements' units, by layer id.
type Frames = std::collections::HashMap<LayerId, [f64; 4]>;

fn source_frames(doc: &Document, l: &Layer, out: &mut Frames) {
    match &l.content {
        LayerContent::Group(g) => g.children.iter().for_each(|c| source_frames(doc, c, out)),
        LayerContent::Smart(sm) => {
            if let Some(b) = crate::smart_cmds::placement_box(doc, sm) {
                out.insert(l.id, b);
            }
        }
        _ => {}
    }
}

/// Rescales `knots` (spanning the box starting at `c0`, `cs` long) to span the frame `t0`, `ts`
/// (which contains it). Returns the knots and whether the frame extends past the box at the start / end.
fn reframe_knots(knots: &[f64], c0: f64, cs: f64, t0: f64, ts: f64) -> (Vec<f64>, bool, bool) {
    let pre = (c0 - t0) / ts > 1e-9;
    let post = (t0 + ts - (c0 + cs)) / ts > 1e-9;
    let mut out: Vec<f64> = Vec::with_capacity(knots.len() + 2);
    if pre {
        out.push(0.0);
    }
    out.extend(knots.iter().map(|k| (c0 + k * cs - t0) / ts));
    if post {
        out.push(1.0);
    }
    // Keep the ends exactly 0 and 1.
    if let Some(f) = out.first_mut() {
        *f = 0.0;
    }
    if let Some(l) = out.last_mut() {
        *l = 1.0;
    }
    (out, pre, post)
}

/// `items` with three more copies of the first / last one at the front (`pre`) / back (`post`).
fn pad<T: Clone>(items: &[T], pre: bool, post: bool) -> Option<Vec<T>> {
    let mut out = Vec::with_capacity(items.len() + 6);
    if pre {
        out.extend(std::iter::repeat_n(items.first()?.clone(), 3));
    }
    out.extend_from_slice(items);
    if post {
        out.extend(std::iter::repeat_n(items.last()?.clone(), 3));
    }
    Some(out)
}

/// A stored smart-object warp from `mesh` (points in source space) whose knots span the source
/// box `c`: the knots are re-expressed over the frame `hull(c, b)` (`b` = the warp box's image in
/// source space), with a degenerate patch padding every side where the frame extends past `c`.
/// The surface over `c` is exactly the mesh's (#4113).
fn content_frame_warp(mesh: &BezierMesh, c: [f64; 4], b: [f64; 4]) -> Option<Warp> {
    let t = [c[0].min(b[0]), c[1].min(b[1]), c[2].max(b[2]), c[3].max(b[3])];
    let (cw, ch) = (c[2] - c[0], c[3] - c[1]);
    if !(cw > 0.0 && ch > 0.0 && t.iter().all(|v| v.is_finite())) {
        return None;
    }
    let (us, left, right) = reframe_knots(&mesh.us, c[0], cw, t[0], t[2] - t[0]);
    let (vs, top, bottom) = reframe_knots(&mesh.vs, c[1], ch, t[1], t[3] - t[1]);
    let rows: Vec<Vec<[f64; 2]>> = mesh.points.chunks(mesh.nx()).map(|r| pad(r, left, right)).collect::<Option<_>>()?;
    let rows = pad(&rows, top, bottom)?;
    let m = BezierMesh { us, vs, points: rows.into_iter().flatten().collect() };
    m.is_valid().then(|| Warp::custom(m, t))
}

/// The stored warp of a smart object whose placement `place` (inverse `inv`) is rotated or
/// distorted: a mesh over the source box `sb` that sends each source point where the document
/// warp `w` sends the point it is placed at, expressed back in source space. Storing the mesh over
/// the bounding box of the skewed warp box instead would cancel the placement (#10325).
fn placed_warp(w: &Warp, place: &Homography, inv: &Homography, sb: [f64; 4]) -> Option<Warp> {
    let mut stored = fit_through(w, place, inv, sb, place)?;
    // The fit has other lines than `w`, so its corner points are kept by where they are, for `smart_warp_to_edit`.
    stored.corners = corners_through(w, inv, sb);
    Some(stored)
}

/// The mesh over the box `sb` that sends each of its points `x` to `inv(w(place(x)))`, with `inv` the inverse of
/// `place`: `w` seen from the other side of `place`. `doc` takes the mesh's output to the document, where its error is
/// measured.
fn fit_through(w: &Warp, place: &Homography, inv: &Homography, sb: [f64; 4], doc: &Homography) -> Option<Warp> {
    let (m, b) = (w.to_mesh(1, 1), w.bounds);
    let (bw, bh) = (b[2] - b[0], b[3] - b[1]);
    if !(bw > 0.0 && bh > 0.0 && sb[2] > sb[0] && sb[3] > sb[1]) {
        return None;
    }
    let at = |u: f64, v: f64| hom_apply(place, [sb[0] + u * (sb[2] - sb[0]), sb[1] + v * (sb[3] - sb[1])]);
    let f = |u: f64, v: f64| {
        let p = at(u, v);
        hom_apply(inv, eval_extended(&m, (p[0] - b[0]) / bw, (p[1] - b[1]) / bh))
    };
    // A narrow patch of the warp can fall between the points of an even grid, so the error is
    // also measured at points inside each of the warp's own patches.
    let (across, down) = (patch_quarters(&m.us), patch_quarters(&m.vs));
    let own: Vec<(f64, f64)> = down
        .iter()
        .flat_map(|&t| across.iter().map(move |&s| hom_apply(inv, [b[0] + s * bw, b[1] + t * bh])))
        .map(|p| ((p[0] - sb[0]) / (sb[2] - sb[0]), (p[1] - sb[1]) / (sb[3] - sb[1])))
        .collect();
    // The distance, in document pixels, between where the fitted `mesh` and the document warp put
    // the points that land inside the warp box (the contents): the worst of it, and the worst in
    // each patch column and patch row.
    let error = |mesh: &BezierMesh| {
        let k = (4 * (mesh.us.len().max(mesh.vs.len()) - 1) + 1).clamp(65, 257);
        let cell = |knots: &[f64], x: f64| knots[1..knots.len() - 1].partition_point(|&q| q < x);
        let (mut worst, mut cols, mut rows) = (0.0f64, vec![0.0f64; mesh.us.len() - 1], vec![0.0f64; mesh.vs.len() - 1]);
        let grid = (0..k).flat_map(|j| (0..k).map(move |i| (i as f64 / (k - 1) as f64, j as f64 / (k - 1) as f64)));
        // Splits leave patches narrower than that grid's spacing, most of all where the box reaches far past the
        // contents (a strong perspective): each patch of the fit is measured inside as well.
        let (us, vs) = (patch_quarters(&mesh.us), patch_quarters(&mesh.vs));
        let inside = vs.iter().flat_map(|&v| us.iter().map(move |&u| (u, v)));
        for (u, v) in grid.chain(own.iter().copied()).chain(inside) {
            let p = at(u, v);
            let (s, t) = ((p[0] - b[0]) / bw, (p[1] - b[1]) / bh);
            if !(0.0..=1.0).contains(&s) || !(0.0..=1.0).contains(&t) {
                continue;
            }
            let (want, got) = (hom_apply(doc, f(u, v)), hom_apply(doc, mesh.eval(u, v)));
            let d = (want[0] - got[0]).hypot(want[1] - got[1]);
            let d = if d.is_nan() { f64::INFINITY } else { d };
            worst = worst.max(d);
            let (ci, ri) = (cell(&mesh.us, u), cell(&mesh.vs, v));
            cols[ci] = cols[ci].max(d);
            rows[ri] = rows[ri].max(d);
        }
        (worst, cols, rows)
    };
    let mut best: Option<(f64, BezierMesh)> = None;
    fn consider(best: &mut Option<(f64, BezierMesh)>, mesh: BezierMesh, e: f64) {
        if best.as_ref().is_none_or(|(be, _)| e < *be) {
            *best = Some((e, mesh));
        }
    }
    // The knots on the warp's own seams first, where the placement keeps the axes (then the fit
    // is exact).
    if let Some((us, vs)) = seam_knots(&m, inv, b, sb) {
        let mesh = BezierMesh::fit(&f, us, vs);
        if mesh.is_valid() {
            let e = error(&mesh).0;
            consider(&mut best, mesh, e);
        }
    }
    // Then patches, from as many as the warp's own mesh (at least 4) up to 64, until the fit is
    // within `PLACED_FIT_TOLERANCE`; the best fit is kept if none gets there. A seam of the
    // warp that crosses the patches at an angle (a rotated placement) puts the error in the
    // patches it crosses, so the knots go where the error is, as well as spread evenly.
    let n0 = m.us.len().max(m.vs.len()).saturating_sub(1).clamp(4, 64);
    let mut n = n0;
    while best.as_ref().is_none_or(|(e, _)| *e > PLACED_FIT_TOLERANCE) {
        let knots: Vec<f64> = (0..=n).map(|i| i as f64 / n as f64).collect();
        let mesh = BezierMesh::fit(&f, knots.clone(), knots);
        if mesh.is_valid() {
            let e = error(&mesh).0;
            consider(&mut best, mesh, e);
        }
        if n >= 64 {
            break;
        }
        n = (n * 2).min(64);
    }
    if best.as_ref().is_none_or(|(e, _)| *e > PLACED_FIT_TOLERANCE) {
        let knots: Vec<f64> = (0..=n0).map(|i| i as f64 / n0 as f64).collect();
        let (mut us, mut vs) = (knots.clone(), knots);
        // Each round splits the patch columns and rows with the most error; at most 32 rounds.
        for _ in 0..32 {
            let mesh = BezierMesh::fit(&f, us.clone(), vs.clone());
            if !mesh.is_valid() {
                break;
            }
            let (e, cols, rows) = error(&mesh);
            consider(&mut best, mesh, e);
            if e <= PLACED_FIT_TOLERANCE {
                break;
            }
            let grown = split_worst(&mut us, &cols) | split_worst(&mut vs, &rows);
            if !grown {
                break;
            }
        }
    }
    best.map(|(_, mesh)| Warp::custom(mesh, sb))
}

/// Splits in the middle the cells of `knots` whose error in `errs` is within half of the worst
/// (the worst first), while there is room for 64 cells. Whether any was split.
fn split_worst(knots: &mut Vec<f64>, errs: &[f64]) -> bool {
    let worst = errs.iter().copied().fold(0.0f64, f64::max);
    let mut order: Vec<usize> = (0..errs.len()).filter(|&i| errs[i] > 0.5 * worst && errs[i] > PLACED_FIT_TOLERANCE).collect();
    order.sort_by(|&a, &b| errs[b].total_cmp(&errs[a]));
    order.truncate(64usize.saturating_sub(errs.len()));
    order.sort_unstable_by(|a, b| b.cmp(a));
    for &i in &order {
        let mid = 0.5 * (knots[i] + knots[i + 1]);
        knots.insert(i + 1, mid);
    }
    !order.is_empty()
}

/// How far, in document pixels, [`placed_warp`]'s fit may stray from the document warp inside the
/// contents before it takes more patches.
const PLACED_FIT_TOLERANCE: f64 = 0.25;

/// How far, in document pixels, the grid [`even_grid`] reads back may stray from the stored warp, itself a fit within
/// [`PLACED_FIT_TOLERANCE`] of the grid it was made from, or a little worse under a strong perspective.
const EVEN_GRID_TOLERANCE: f64 = 4.0 * PLACED_FIT_TOLERANCE;

/// The knots, over the source box `sb`, that put the patch seams of the warp mesh `m` (over the
/// document box `b`) on the fit's patch edges, for a placement `inv` (its inverse) that keeps the
/// axes: scales, flips and moves, or turns by a multiple of 90 degrees. The warp then is bicubic
/// on each patch, and the fit exact. `None` for any other placement.
fn seam_knots(m: &BezierMesh, inv: &Homography, b: [f64; 4], sb: [f64; 4]) -> Option<(Vec<f64>, Vec<f64>)> {
    let h = inv.0;
    let (sw, sh) = (sb[2] - sb[0], sb[3] - sb[1]);
    let small = |a: f64, c: f64, d: f64| a.abs() <= 1e-9 * (c.abs() + d.abs());
    if !(sw > 0.0 && sh > 0.0) || h[8] == 0.0 || h[6] != 0.0 || h[7] != 0.0 {
        return None;
    }
    let straight = small(h[1], h[0], h[4]) && small(h[3], h[0], h[4]);
    let swapped = small(h[0], h[1], h[3]) && small(h[4], h[1], h[3]);
    // A seam of the warp at normalised `s` across / `t` down, as the source coordinate it lands on.
    let seam_x = |s: f64, axis: usize| hom_apply(inv, [b[0] + s * (b[2] - b[0]), b[1]])[axis];
    let seam_y = |t: f64, axis: usize| hom_apply(inv, [b[0], b[1] + t * (b[3] - b[1])])[axis];
    let (us, vs): (Vec<f64>, Vec<f64>) = if straight {
        (m.us.iter().map(|&s| (seam_x(s, 0) - sb[0]) / sw).collect(), m.vs.iter().map(|&t| (seam_y(t, 1) - sb[1]) / sh).collect())
    } else if swapped {
        (m.vs.iter().map(|&t| (seam_y(t, 0) - sb[0]) / sw).collect(), m.us.iter().map(|&s| (seam_x(s, 1) - sb[1]) / sh).collect())
    } else {
        return None;
    };
    Some((tidy_knots(us)?, tidy_knots(vs)?))
}

/// `k` sorted, without repeats, its ends at exactly 0 and 1 (`None` when they aren't about there,
/// or there are more than a mesh takes).
fn tidy_knots(mut k: Vec<f64>) -> Option<Vec<f64>> {
    if k.iter().any(|v| !v.is_finite()) {
        return None;
    }
    k.sort_by(f64::total_cmp);
    let mut out: Vec<f64> = Vec::with_capacity(k.len());
    for v in k {
        if out.last().is_none_or(|&l| v - l > 1e-9) {
            out.push(v);
        }
    }
    let (first, last) = (*out.first()?, *out.last()?);
    if out.len() < 2 || first.abs() > 1e-6 || (last - 1.0).abs() > 1e-6 {
        return None;
    }
    *out.first_mut()? = 0.0;
    *out.last_mut()? = 1.0;
    (out.len() <= 65 && out.windows(2).all(|w| w[1] > w[0])).then_some(out)
}

/// `m` at normalised `(s, t)` as [`BezierMesh::eval`], but past `0..=1` the edge patch's
/// polynomial goes on instead of clamping: [`placed_warp`]'s patches straddle the warp box's edge,
/// and a clamped map has a kink there that the fit would spread into the contents.
fn eval_extended(m: &BezierMesh, s: f64, t: f64) -> [f64; 2] {
    let local = |k: &[f64], s: f64| -> Option<(usize, f64)> {
        let last = k.len().checked_sub(2)?;
        let i = k.get(1..=last)?.partition_point(|&x| x < s);
        let (k0, k1) = (*k.get(i)?, *k.get(i + 1)?);
        if k1 > k0 { Some((i, (s - k0) / (k1 - k0))) } else { None }
    };
    let (Some((pi, a)), Some((pj, b))) = (local(&m.us, s), local(&m.vs, t)) else { return m.eval(s, t) };
    let bern = |a: f64| [(1.0 - a).powi(3), 3.0 * a * (1.0 - a).powi(2), 3.0 * a * a * (1.0 - a), a.powi(3)];
    let (ba, bb) = (bern(a), bern(b));
    let mut out = [0.0; 2];
    for (j, wb) in bb.iter().enumerate() {
        for (i, wa) in ba.iter().enumerate() {
            let p = m.point(3 * pi + i, 3 * pj + j);
            out[0] += wa * wb * p[0];
            out[1] += wa * wb * p[1];
        }
    }
    out
}

/// Largest warp frame side: far above any real layer, far below what would exhaust memory.
const MAX_WARP_SIDE: u32 = 100_000;

fn target(s: &Session, cmd: &str, p: &Value) -> Result<(LayerId, Rect)> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let id = crate::commands::layer_param(s, p)?;
    let layer = st.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    // Warp on type bends its text box: `rect` and the layer's pixel bounds are not used, so neither can refuse it.
    if let LayerContent::Text(t) = &layer.content
        && let Some(b) = type_warp_box(&st.doc, t)
    {
        return Ok((id, b.doc));
    }
    let rect = match p.get("rect").and_then(Value::as_array) {
        Some(r) if r.len() == 4 => {
            let v: Vec<i32> = r.iter().map(|x| x.as_f64().unwrap_or(0.0).round() as i32).collect();
            Rect::new(v[0], v[1], v[2], v[3])
        }
        _ => warp_bounds(&st.doc, layer),
    };
    if rect.is_empty() {
        return Err(bad(cmd, "nothing to warp"));
    }
    let (w, h) = (rect.width(), rect.height());
    if w > MAX_WARP_SIDE || h > MAX_WARP_SIDE {
        return Err(bad(cmd, format!("rect too large for warp: {w} x {h} (max {MAX_WARP_SIDE} per side)")));
    }
    Ok((id, rect))
}

/// The Warp Text settings a transform warp gives a type layer: a preset style (or none) keeps the
/// type editable, as Photoshop's Edit › Transform › Warp on type does (#3004).
fn type_warp(cmd: &str, w: &Warp) -> Result<Option<photocraft_doc::text::TextWarp>> {
    let clamp = |v: f64| if v.is_finite() { v.clamp(-100.0, 100.0) as f32 } else { 0.0 };
    match w.style {
        // A style with no bend or distortion is no Warp Text (#12499): over type the bar offers no
        // None, so Bend, H and V at 0 is how a stored Warp Text is taken off.
        WarpStyle::None => Ok(None),
        _ if w.is_identity() => Ok(None),
        WarpStyle::Custom => Err(bad(cmd, "type can only take a warp style (arc, flag, …); a custom mesh needs rasterized type")),
        // Its values are in the document's pixels: [`type_cylinder`] stores them over the text box.
        WarpStyle::Cylinder => Err(bad(cmd, "a cylinder on type needs the layer's text box")),
        s => Ok(Some(photocraft_doc::text::TextWarp {
            style: s.psd_name().into(),
            value: clamp(w.bend),
            horizontal_distortion: clamp(w.h_distort),
            vertical_distortion: clamp(w.v_distort),
            horizontal: !w.vertical,
            ..Default::default()
        })),
    }
}

/// The box a type layer's warp bends (the text crate's `warp_box`, which the renderer warps over), in
/// text space and in the document. Warp mode frames the document side, so the values of a Cylinder,
/// which are coordinates and not percentages, mean the same on both sides (#28577).
#[derive(Clone, Copy, Debug)]
pub struct TypeWarpBox {
    text: [f64; 4],
    /// The box in the document, on whole pixels.
    pub doc: Rect,
    /// The layer mirrors its text left to right / top to bottom.
    mirrored: [bool; 2],
}

/// The [`TypeWarpBox`] of `t`: through a matrix that turns or skews, the box around it. `None` for
/// type on a path, which no warp bends, and for type with no lines.
pub fn type_warp_box(doc: &Document, t: &photocraft_doc::TextLayer) -> Option<TypeWarpBox> {
    if photocraft_text::warp::Warp::on_path(&t.shape).is_some() {
        return None;
    }
    let layout = photocraft_text::shared().lock().unwrap_or_else(std::sync::PoisonError::into_inner).layout(t, doc.resolution_dpi);
    let text = photocraft_text::render::warp_box(&layout, t)?.map(f64::from);
    let [a, b, c, d, e, f] = t.transform.m;
    let corners = [(text[0], text[1]), (text[2], text[1]), (text[2], text[3]), (text[0], text[3])].map(|(x, y)| (a * x + c * y + e, b * x + d * y + f));
    let r = corners.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |r, p| [r[0].min(p.0), r[1].min(p.1), r[2].max(p.0), r[3].max(p.1)]);
    if !r.iter().chain(&text).all(|v| v.is_finite()) || text[2] <= text[0] || text[3] <= text[1] {
        return None;
    }
    let rect = Rect::new(r[0].round() as i32, r[1].round() as i32, r[2].round() as i32, r[3].round() as i32);
    let upright = b == 0.0 && c == 0.0;
    (!rect.is_empty()).then_some(TypeWarpBox { text, doc: rect, mirrored: [upright && a < 0.0, upright && d < 0.0] })
}

impl TypeWarpBox {
    /// A Cylinder's seven values carried from the box `from` onto the box `to`. The ellipses' depths
    /// are in units of the half axis, so they follow the change of aspect. A mirrored layer swaps the
    /// silhouettes or the edges, which leaves the cylinder's shape the same.
    fn carry(&self, v: [f64; 7], from: [f64; 4], to: [f64; 4]) -> [f64; 7] {
        let [mx, my] = self.mirrored;
        let (sx, sy) = ((to[2] - to[0]) / (from[2] - from[0]), (to[3] - to[1]) / (from[3] - from[1]));
        let x = |x: f64| if mx { to[2] - (x - from[0]) * sx } else { to[0] + (x - from[0]) * sx };
        let y = |y: f64| if my { to[3] - (y - from[1]) * sy } else { to[1] + (y - from[1]) * sy };
        let k = sy / sx;
        let [left, right] = if mx { [v[2], v[0]] } else { [v[0], v[2]] }.map(x);
        let [bottom, top] = if my { [v[3], v[1]] } else { [v[1], v[3]] }.map(y);
        let [top_depth, bottom_depth] = if my { [-v[5] * k, -v[4] * k] } else { [v[4] * k, v[5] * k] };
        [left, bottom, right, top, top_depth, bottom_depth, v[6]]
    }

    fn doc_f(&self) -> [f64; 4] {
        rect_f(self.doc)
    }
}

/// The Cylinder a type layer stores for the document-space cylinder `w`.
fn type_cylinder(s: &Session, cmd: &str, id: LayerId, w: &Warp) -> Result<photocraft_doc::text::TextWarp> {
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let Some(LayerContent::Text(t)) = doc.layer(id).map(|l| &l.content) else { return Err(EngineError::NoLayer(id)) };
    let b = type_warp_box(doc, t).ok_or_else(|| bad(cmd, "a cylinder needs type with visible lines that is not on a path"))?;
    let v: [f64; 7] = w.values.as_slice().try_into().map_err(|_| bad(cmd, CYLINDER_VALUES))?;
    let tw = photocraft_doc::text::TextWarp {
        style: WarpStyle::Cylinder.psd_name().into(),
        horizontal: true,
        values: b.carry(v, b.doc_f(), b.text).to_vec(),
        ..Default::default()
    };
    // What the renderer can't draw is refused, not stored flat.
    match photocraft_text::warp::Warp::new(&tw, b.text.map(|v| v as f32)) {
        Some(_) => Ok(tw),
        None => Err(bad(cmd, CYLINDER_TOO_FAR)),
    }
}

/// A type layer's stored Cylinder in document space, for editing. `None` for any other warp.
pub fn type_cylinder_doc_space(doc: &Document, t: &photocraft_doc::TextLayer) -> Option<Warp> {
    let w = t.warp.as_ref().filter(|w| photocraft_text::warp::is_cylinder(w))?;
    let b = type_warp_box(doc, t)?;
    photocraft_text::warp::Warp::new(w, b.text.map(|v| v as f32))?;
    Warp::cylinder(&b.carry(w.values.as_slice().try_into().ok()?, b.text, b.doc_f()), b.doc_f())
}

/// Whether two Warp Text settings are the same. A Cylinder's values pass through the document's
/// pixels and back, which leaves rounding noise in them, and its bend (a PSD can carry one) is not used.
fn same_type_warp(a: Option<&photocraft_doc::text::TextWarp>, b: Option<&photocraft_doc::text::TextWarp>) -> bool {
    let (Some(a), Some(b)) = (a, b) else { return a == b };
    let near = |x: f64, y: f64| (x - y).abs() <= 1e-9 * (1.0 + x.abs().max(y.abs()));
    a.values.len() == b.values.len()
        && a.values.iter().zip(&b.values).all(|(x, y)| near(*x, *y))
        && photocraft_doc::text::TextWarp {
            values: b.values.clone(),
            value: if photocraft_text::warp::is_cylinder(a) { b.value } else { a.value },
            ..a.clone()
        } == *b
}

/// Refuses a layer whose position is locked, by its own locks or those it inherits from its groups.
fn refuse_locked(s: &Session, id: LayerId) -> Result<()> {
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let l = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    let locks = l.locks.union(crate::transform_cmds::group_locks(doc, id));
    if locks.position || locks.all {
        return Err(EngineError::Other(format!("layer \"{}\" is locked", l.name)));
    }
    Ok(())
}

/// The `move` of a warp on type: whole document pixels, `(0, 0)` when absent. A whole number sent as a JSON float
/// (`3.0`) counts, as for the engine's other integer parameters; a fraction is refused, and so is a value outside the
/// 32-bit coordinate range.
fn type_move(cmd: &str, p: &Value) -> Result<(i32, i32)> {
    let whole = |v: &Value| -> Result<i32> {
        let n = v
            .as_i64()
            .or_else(|| v.as_f64().filter(|f| f.is_finite() && f.fract() == 0.0).map(|f| f as i64))
            .ok_or_else(|| bad(cmd, "`move` must be [dx, dy] in whole pixels"))?;
        i32::try_from(n).map_err(|_| bad(cmd, format!("`move` = {n} is outside the 32-bit coordinate range")))
    };
    match p.get("move") {
        None | Some(Value::Null) => Ok((0, 0)),
        Some(v) => match v.as_array().map(Vec::as_slice) {
            Some([dx, dy]) => Ok((whole(dx)?, whole(dy)?)),
            _ => Err(bad(cmd, "`move` must be [dx, dy] in whole pixels")),
        },
    }
}

/// Warp on a type layer sets its Warp Text style and moves the layer by `by`: one history step, and the type stays
/// editable. A Cylinder's values are in the document before the move. A move is refused on a hidden layer, as
/// `layer.translate` refuses it, except when the app applies its open Warp box ([`Session::committing_warp_box`]).
fn warp_type_layer(s: &mut Session, cmd: &str, id: LayerId, w: &Warp, by: (i32, i32), label: &str) -> Result<Value> {
    let tw = if w.style == WarpStyle::Cylinder { type_cylinder(s, cmd, id, w).map(Some) } else { type_warp(cmd, w) };
    let stored = s.active().and_then(|d| d.doc.layer(id)).map(|l| &l.content);
    let unchanged = matches!((&tw, stored), (Ok(tw), Some(LayerContent::Text(t))) if same_type_warp(t.warp.as_ref(), tw.as_ref()));
    if unchanged && by == (0, 0) {
        return Ok(json!({"layer": id.0, "changed": false}));
    }
    // A lock is reported before anything wrong with the warp itself.
    refuse_locked(s, id)?;
    let tw = tw?;
    // A Cylinder's values can reach far past the type: one too large to draw is refused, not stored blank.
    let mut drawn = None;
    if !unchanged
        && tw.as_ref().is_some_and(photocraft_text::warp::is_cylinder)
        && let Some(doc) = s.active().map(|d| &d.doc)
        && let Some(LayerContent::Text(t)) = doc.layer(id).map(|l| &l.content)
    {
        let mut t = t.clone();
        t.warp = tw.clone();
        crate::type_cmds::refresh_checked(doc, &mut t).map_err(|_| bad(cmd, "the cylinder is too large to draw"))?;
        drawn = Some(t);
    }
    let mut shift = (0, 0);
    let open_box = s.committing_warp_box;
    s.edit(label, |doc, _| {
        let before = doc.clone();
        let (dpi, format) = (doc.resolution_dpi, doc.pixel_format());
        // The move is `layer.translate`'s, so a layer it refuses for being hidden (its own or a group's) is not moved here.
        // The app's open box still commits it.
        if by != (0, 0) && !open_box && !crate::hidden_target::shown(&before, id) {
            return Err(EngineError::Other(crate::hidden_target::HIDDEN.into()));
        }
        let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
        let LayerContent::Text(t) = &mut l.content else { return Err(EngineError::Other("not a type layer".into())) };
        // A move alone keeps the rendering of the type, as `layer.translate` does.
        if let Some(drawn) = drawn {
            *t = drawn;
        } else if !unchanged {
            t.warp = tw.clone();
            crate::type_cmds::refresh_at(dpi, format, t);
        }
        if by != (0, 0) {
            shift = crate::layer_multi_cmds::move_layer_fitting(doc, &before, id, by.0, by.1)?;
        }
        Ok(())
    })?;
    crate::artboard_cmds::follow_shift(s, shift);
    Ok(json!({"layer": id.0, "changed": true, "warp": tw}))
}

/// The History step a warp makes: "Warp" (Edit › Transform › Warp), or "Free Transform" for a
/// warp committed from a Free Transform session's warp toggle (#17579). Any other name is refused.
fn step_name(cmd: &str, p: &Value) -> Result<&'static str> {
    match p.get("stepName") {
        None | Some(Value::Null) => Ok("Warp"),
        Some(Value::String(n)) if n == "Warp" => Ok("Warp"),
        Some(Value::String(n)) if n == "Free Transform" => Ok("Free Transform"),
        Some(_) => Err(bad(cmd, "`stepName` must be \"Warp\" or \"Free Transform\"")),
    }
}

/// Lift only scalar samples inside the source frame, leaving all other samples in place.
/// Coverage also includes default-valued samples, which must move with a selected mask.
fn warp_scalar(s: &Surface, selection: Option<&Surface>, frame: Rect, w: &Warp, interp: Interp, fill: Option<f32>, ctl: &Interrupt) -> Result<Surface> {
    let area = selection.map_or(frame, |sel| frame.intersect(&sel.content_bounds()));
    let mut coverage = Surface::new(photocraft_color::PixelFormat::new(photocraft_color::ColorMode::Grayscale, photocraft_color::SampleType::F32, false));
    for tile in area.tiles() {
        cancelled(ctl)?;
        let r = tile.rect().intersect(&area);
        let values = match selection {
            Some(sel) => crate::allocation::read_region(sel, r, "clipping a Warp selection")?,
            None => crate::allocation::filled(r.width() as usize * r.height() as usize, 1.0, "framing a channel Warp")?,
        };
        coverage.try_write_region(r, &values)?;
    }
    let map = |x, y| w.map(x, y);
    crate::transform_cmds::place_gray_selection(
        s,
        &coverage,
        &|src, bounds| warp_mesh_surface_checked(src, bounds, &map, Fold::IN_PLACE, interp, Outline::Antialiased, ctl)?.ok_or(EngineError::Cancelled),
        &|_| Err(bad("edit.transform.warp", "expected a scalar channel")),
        fill.or_else(|| s.default_pixel().first().copied()),
        ctl,
    )
}

/// Price the mesh's actual destination grid, including the resampler's one-pixel border.
/// This runs before native-plane extraction, inside the cancellable worker.
fn check_scalar_budget(doc: &Document, layer: Option<LayerId>, params: &Value, frame: Rect, warp: &Warp, ctl: &Interrupt) -> Result<()> {
    let map = |x, y| warp.map(x, y);
    let (nx, ny) = photocraft_algo::warp::mesh_grid(frame, &map);
    let mut b = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    for y in 0..=ny {
        cancelled(ctl)?;
        for x in 0..=nx {
            let (u, v) = map(
                f64::from(frame.x0) + f64::from(frame.width()) * x as f64 / nx as f64,
                f64::from(frame.y0) + f64::from(frame.height()) * y as f64 / ny as f64,
            );
            if [u, v].iter().any(|n| !n.is_finite() || n.abs() > f64::from(1 << 28)) {
                return Err(bad("edit.transform.warp", "warp coordinates are out of range"));
            }
            b = [b[0].min(u), b[1].min(v), b[2].max(u), b[3].max(v)];
        }
    }
    check_scalar_output(doc, layer, params, b)
}

fn check_scalar_output(doc: &Document, layer: Option<LayerId>, params: &Value, b: [f64; 4]) -> Result<()> {
    crate::channel_transform::retained_source_bytes(doc, layer, params)?;
    if crate::channel_transform::is_color(params) {
        let original = crate::channel_transform::native_area(doc, layer)?;
        let output = Rect::new(b[0].floor() as i32, b[1].floor() as i32, b[2].ceil() as i32, b[3].ceil() as i32).inflate(1);
        crate::channel_transform::validate_area(original.union(&output))?;
    }
    let width = (b[2].ceil() - b[0].floor()).max(0.0) as u64;
    let height = (b[3].ceil() - b[1].floor()).max(0.0) as u64;
    let fmt = if crate::channel_transform::is_color(params) {
        let sample = doc
            .layer(layer.ok_or_else(|| bad("edit.transform.warp", "no active layer"))?)
            .and_then(|l| l.surface())
            .ok_or_else(|| bad("edit.transform.warp", "missing raster layer"))?
            .format()
            .sample;
        photocraft_color::PixelFormat::new(photocraft_color::ColorMode::Grayscale, sample, false)
    } else {
        crate::transform_cmds::lone_target(doc, layer, params)?.ok_or_else(|| bad("edit.transform.warp", "missing transform channel"))?.format()
    };
    for format in std::iter::once(fmt).chain(doc.selection.iter().map(Surface::format)) {
        crate::transform_cmds::check_output_budget(width.saturating_add(2), height.saturating_add(2), "mask or channel", format)?;
    }
    Ok(())
}

/// Validate a scalar Warp frame without allocating raster pixels.
fn scalar_frame(rect: [f64; 4], w: &Warp) -> Result<(Rect, [f64; 4])> {
    if rect.iter().any(|v| !v.is_finite() || v.abs() > f64::from(1 << 28)) || rect[2] <= rect[0] || rect[3] <= rect[1] {
        return Err(bad("edit.transform.warp", "warp frame is empty or out of range"));
    }
    let frame = Rect::new(rect[0].floor() as i32, rect[1].floor() as i32, rect[2].ceil() as i32, rect[3].ceil() as i32);
    crate::channel_transform::validate_area(frame)?;
    let mesh = w.to_mesh(1, 1);
    let b = mesh
        .points
        .iter()
        .fold([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY], |b, v| [b[0].min(v[0]), b[1].min(v[1]), b[2].max(v[0]), b[3].max(v[1])]);
    if mesh.points.iter().flatten().any(|v| !v.is_finite() || v.abs() > f64::from(1 << 28)) {
        return Err(bad("edit.transform.warp", "warp coordinates are out of range"));
    }
    crate::channel_transform::validate_area(Rect::new(b[0].floor() as i32, b[1].floor() as i32, b[2].ceil() as i32, b[3].ceil() as i32))?;
    Ok((frame, b))
}

/// Native metadata/output pricing shared with interactive channel previews.
pub fn check_channel_warp_geometry(doc: &Document, layer: Option<LayerId>, params: &Value, rect: [f64; 4], warp: &Warp) -> Result<()> {
    let (frame, hull) = scalar_frame(rect, warp)?;
    if warp.is_identity() {
        crate::channel_transform::retained_source_bytes(doc, layer, params)?;
        return Ok(());
    }
    // A custom Bezier surface stays inside its control hull for UVs in 0..1.
    // Price that enclosing box first: ordinary interactive drags need no native mesh-grid
    // traversal. An unusually large hull falls back to the exact worker pricing below.
    let bounds = warp.bounds;
    if matches!(warp.style, WarpStyle::Custom | WarpStyle::Cylinder)
        && warp.mesh.is_some()
        && f64::from(frame.x0) >= bounds[0]
        && f64::from(frame.y0) >= bounds[1]
        && f64::from(frame.x1) <= bounds[2]
        && f64::from(frame.y1) <= bounds[3]
        && check_scalar_output(doc, layer, params, hull).is_ok()
    {
        return Ok(());
    }
    check_scalar_budget(doc, layer, params, frame, warp, &Interrupt::NONE).map_err(|e| bad("edit.transform.warp", e.to_string()))
}

fn apply(s: &mut Session, p: &Value, cmd: &str) -> Result<Value> {
    let label = step_name(cmd, p)?;
    // Session admission has resolved both Warp commands to the exact receiver.
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let layer = p.get("layer").and_then(Value::as_u64).map(LayerId).or(st.active_layer);
    let isolated_bounds = if p["target"] == "pixels" { None } else { crate::channel_transform::source_bounds(&st.doc, layer, p)? };
    if let Some(bounds) = isolated_bounds {
        if p.get("move").is_some_and(|v| !v.is_null()) {
            return Err(bad(cmd, "`move` is for type layers, not isolated channels"));
        }
        let mut rect = match p.get("rect") {
            Some(r) => {
                let r: [f64; 4] = serde_json::from_value(r.clone()).map_err(|_| bad(cmd, "rect must contain four numbers"))?;
                if r.iter().any(|v| !v.is_finite() || v.abs() > f64::from(1 << 28)) {
                    return Err(bad(cmd, "warp frame is out of range"));
                }
                r
            }
            None => rect_f(bounds),
        };
        let w = warp_from_params(cmd, p, rect)?;
        // A complete inline warp carries its source frame. An explicit rect can restrict it.
        if p.get("rect").is_none() && p.get("warp").is_some() {
            rect = w.bounds;
        }
        let (frame, _) = scalar_frame(rect, &w)?;
        if w.is_identity() {
            return Ok(json!({"changed": false}));
        }
        let interp = Interp::parse(p.get("interpolation").and_then(Value::as_str).unwrap_or("bicubic"));
        let params = p.clone();
        let background = s.tools.background;
        return crate::jobs::edit_job(
            s,
            label,
            move |doc, _, ctx| {
                ctx.stage(0.0, 1.0, "Warping channels", |ctl| {
                    cancelled(ctl)?;
                    check_scalar_budget(doc, layer, &params, frame, &w, ctl)?;
                    let planes = crate::channel_transform::planes_with_interrupt(doc, layer, &params, background, ctl)?
                        .ok_or_else(|| bad("edit.transform.warp", "missing transform channels"))?;
                    let coverage = doc
                        .selection
                        .as_ref()
                        .filter(|s| crate::channel_transform::has_implicit_coverage(s))
                        .map(|s| crate::channel_transform::finite_selection(s, doc.bounds(), ctl))
                        .transpose()?;
                    for plane in &planes {
                        cancelled(ctl)?;
                        let selection = coverage.as_ref().or(doc.selection.as_ref());
                        let moved = warp_scalar(&plane.surface, selection, frame, &w, interp, Some(plane.cut_fill), ctl)?;
                        plane.write(doc, layer, moved, ctl)?;
                    }
                    if let Some(sel) = coverage.as_ref().or(doc.selection.as_ref()) {
                        doc.selection = Some(warp_scalar(sel, None, frame, &w, Interp::Bilinear, None, ctl)?).filter(|s| !s.content_bounds().is_empty());
                    }
                    cancelled(ctl)
                })
            },
            move |()| json!({"changed":true, "rect":rect}),
        );
    }
    let (id, rect) = target(s, cmd, p)?;
    let w = warp_from_params(cmd, p, rect_f(rect))?;
    if matches!(s.active().and_then(|d| d.doc.layer(id)).map(|l| &l.content), Some(LayerContent::Text(_))) {
        return warp_type_layer(s, cmd, id, &w, type_move(cmd, p)?, label);
    }
    if p.get("move").is_some_and(|v| !v.is_null()) {
        return Err(bad(cmd, "`move` is for type layers; move the warp's own points on any other layer"));
    }
    let is_smart = matches!(s.active().and_then(|d| d.doc.layer(id)).map(|l| &l.content), Some(LayerContent::Smart(_)));
    if w.is_identity() && !is_smart {
        return Ok(json!({"layer": id.0, "changed": false}));
    }
    // An untouched stored warp (Warp mode, then Enter) stays as it is, with no history step.
    let no_mesh = p.get("mesh").is_none();
    if no_mesh && s.active().is_some_and(|d| d.doc.layer(id).is_some_and(|l| is_stored_cylinder(l, &w))) {
        return Ok(json!({"layer": id.0, "changed": false}));
    }
    // Refused here, before a job starts, so dispatch can put back the floating selection it dropped: a worker's
    // refusal comes after dispatch has returned. `warp_layer_inner` still checks, on the document the worker has.
    if let Some(st) = s.active() {
        let l = st.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
        // The Background's position lock never counts: it becomes a normal layer, or only its selected pixels move.
        let locks = crate::transform_cmds::transform_locks(l, crate::transform_cmds::group_locks(&st.doc, id), st.doc.is_background(id));
        refuse_locked_or_generative(locks, l, st.doc.selection.is_some() && !l.is_group())?;
    }
    // Under a turned placement that is told from the stored warp fitted for editing, which reads the source and fits
    // grids: in the job, where it can be cancelled and does not hold up the caller.
    let compare_fit = no_mesh && s.active().is_some_and(|d| d.doc.layer(id).is_some_and(is_fitted_for_editing));
    let interp = Interp::parse(p.get("interpolation").and_then(Value::as_str).unwrap_or("bicubic"));
    // Preferences › General › Image Interpolation at Nearest Neighbor turns off the antialiasing of
    // the warped outline (measured), whatever `interpolation` the warp samples with.
    let outline = if s.prefs().general.image_interpolation == crate::prefs::Interpolation::Nearest { Outline::Hard } else { Outline::Antialiased };
    let content_knots = p.get("mesh").is_some() && p.get("warp").is_none();
    let background = s.tools.background;
    // A background job when started with `Session::start` (as Free Transform, #4218): the warp of
    // a large layer runs on a worker with progress, and can be cancelled.
    // A smart object's warp is a Free Transform step in the reference; the rest stay Warp (#12492).
    let step = if is_smart { "Free Transform" } else { label };
    let changed = move || json!({"layer": id.0, "changed": true, "rect": [rect.x0, rect.y0, rect.x1, rect.y1]});
    let compare = w.clone();
    let warp = move |doc: &mut Document, _: &mut Option<LayerId>, ctx: &crate::jobs::JobCtx| {
        ctx.stage(0.0, 1.0, "Warping", |ctl| warp_doc(doc, id, &w, rect, ((interp, outline), background), content_knots, ctl))
    };
    if !compare_fit {
        return crate::jobs::edit_job(s, step, warp, move |()| changed());
    }
    crate::jobs::edit_job_unless_same(
        s,
        step,
        move |doc, ctx| is_stored_fit(doc, id, &compare, ctx),
        warp,
        move |done| done.map_or_else(|| json!({"layer": id.0, "changed": false}), |()| changed()),
    )
}

/// The edit of [`apply`]: the layer and the selection outline. `background` is the background colour.
fn warp_doc(
    doc: &mut Document,
    id: LayerId,
    w: &Warp,
    rect: Rect,
    (look, background): ((Interp, Outline), [f32; 4]),
    content_knots: bool,
    ctl: &Interrupt,
) -> Result<()> {
    // As Free Transform: an Indexed Color document keeps to the colours of its table (#27070).
    let look = if doc.mode == photocraft_color::ColorMode::Indexed { (Interp::Nearest, Outline::Hard) } else { look };
    let sel = crate::transform_cmds::lifting_selection(doc, doc.selection.clone())?;
    let frames = content_knots.then(|| {
        let mut f = Frames::new();
        if let Some(l) = doc.layer(id) {
            source_frames(doc, l, &mut f);
        }
        f
    });
    let is_group = doc.layer(id).is_some_and(Layer::is_group);
    let carries = crate::transform_cmds::carries_selection(doc, &[id]);
    let group = crate::transform_cmds::group_locks(doc, id);
    // A selected part of the Background moves over the background colour and leaves it the Background.
    let fill = crate::transform_cmds::Vacated::of(doc, id, background);
    if fill.is_none() {
        crate::extra_cmds::background_to_layer(doc, id);
    }
    let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
    let lift = sel.as_ref().filter(|_| !is_group).map(|sel| Lift { sel, fill });
    warp_layer(lift, group, l, w, rect, look, frames.as_ref(), ctl)?;
    let snapshot = doc.clone();
    if let Some(l) = doc.layer_mut(id) {
        crate::transform_cmds::refresh_text(&snapshot, l);
    }
    if let Some(sel) = doc.selection.as_ref().filter(|_| carries) {
        doc.selection = Some(warp_mesh_gray_checked(sel, &|x, y| w.map(x, y), Fold::IN_PLACE, Interp::Bilinear, ctl)?.ok_or(EngineError::Cancelled)?)
            .filter(|s| !s.content_bounds().is_empty());
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub enum Split {
    Crosswise,
    Horizontal,
    Vertical,
    Remove,
}

/// Applies a split (or removes the split nearest `at`) on `w`'s mesh (presets become custom).
pub fn split_warp(w: &Warp, at: Option<[f64; 2]>, how: Split) -> Option<Warp> {
    split_warp_inner(w, at, how, None)
}

fn split_warp_inner(w: &Warp, at: Option<[f64; 2]>, how: Split, picked_anchor: Option<usize>) -> Option<Warp> {
    // The Default grid's thirds are guide lines of its one patch, not sections: a split adds only its own line (#27820).
    let mut mesh = w.to_mesh(1, 1);
    let (s, t) = match at {
        Some(p) => mesh.param_at(p),
        None => (0.5, 0.5),
    };
    // Split inside the patch: the middle of the patch containing (s, t) when no point is given.
    let mid = |k: &[f64], v: f64| {
        let i = k.windows(2).position(|w| v <= w[1]).unwrap_or(k.len() - 2);
        (k[i] + k[i + 1]) / 2.0
    };
    let (s, t) = if at.is_some() { (s, t) } else { (mid(&mesh.us, s), mid(&mesh.vs, t)) };
    let ok = match how {
        // Where the mesh refuses one of the lines (at an edge, on another line, or at a limit), the other one is made.
        Split::Crosswise => {
            let a = mesh.split_u(s);
            let b = mesh.split_v(t);
            a || b
        }
        // A horizontal split line divides rows; a vertical one divides columns.
        Split::Horizontal => mesh.split_v(t),
        Split::Vertical => mesh.split_u(s),
        Split::Remove => remove_split(&mut mesh, s, t, if at.is_none() { picked_anchor } else { None }),
    };
    ok.then(|| Warp::custom(mesh, w.bounds).with_corners(&w.corners))
}

fn remove_split(mesh: &mut BezierMesh, s: f64, t: f64, picked: Option<usize>) -> bool {
    // Use the anchor's knot directly. Inverting a deformed mesh can land in a different patch.
    if let Some(index) = picked.filter(|&i| i < mesh.points.len()) {
        let (nx, ny) = (mesh.nx(), mesh.ny());
        let (x, y) = (index % nx, index / nx);
        if x.is_multiple_of(3) && y.is_multiple_of(3) {
            let vertical = x > 0 && x < nx - 1;
            let horizontal = y > 0 && y < ny - 1;
            // A crossing names both of its lines, wherever they lie from the grid's centre (#27818).
            if vertical && horizontal {
                return mesh.remove_split_u(x / 3) && mesh.remove_split_v(y / 3);
            }
            if vertical {
                return mesh.remove_split_u(x / 3);
            }
            if horizontal {
                return mesh.remove_split_v(y / 3);
            }
        }
    }

    let near = |k: &[f64], v: f64| (1..k.len() - 1).min_by(|a, b| (k[*a] - v).abs().total_cmp(&(k[*b] - v).abs()));
    let (iu, iv) = (near(&mesh.us, s), near(&mesh.vs, t));
    let du = iu.map_or(f64::MAX, |i| (mesh.us[i] - s).abs());
    let dv = iv.map_or(f64::MAX, |i| (mesh.vs[i] - t).abs());
    match (iu, iv) {
        (Some(i), _) if du <= dv => mesh.remove_split_u(i),
        (_, Some(i)) => mesh.remove_split_v(i),
        (Some(i), None) => mesh.remove_split_u(i),
        _ => false,
    }
}

fn param_rect(p: &Value) -> [f64; 4] {
    let Some(r) = p.get("rect").and_then(Value::as_array) else {
        return [0.0, 0.0, 1.0, 1.0];
    };
    let at = |i: usize, d: f64| r.get(i).and_then(Value::as_f64).unwrap_or(d);
    [at(0, 0.0), at(1, 0.0), at(2, 1.0), at(3, 1.0)]
}

/// A warp passed inline (`warp`, `mesh` or `style`). `None` means "use the active smart object".
fn inline_warp(cmd: &str, p: &Value) -> Result<Option<Warp>> {
    if p.get("warp").is_none() && p.get("mesh").is_none() && p.get("style").is_none() {
        return Ok(None);
    }
    Ok(Some(warp_from_params(cmd, p, param_rect(p))?))
}

/// These calls only return an edited mesh; they cannot change the stored document warp.
pub(crate) fn inline_edit(id: &str, p: &Value) -> bool {
    matches!(
        id,
        "edit.transform.splitWarpCrosswise"
            | "edit.transform.splitWarpHorizontally"
            | "edit.transform.splitWarpVertically"
            | "edit.transform.removeWarpSplit"
            | "edit.transform.warpGrid"
            | "edit.transform.convertWarpAnchorPoint"
    ) && (p.get("warp").is_some() || p.get("mesh").is_some() || p.get("style").is_some())
}

/// Refuses the options that only describe an inline warp, for a call on the active smart object's.
fn refuse_inline_options(cmd: &str, p: &Value) -> Result<()> {
    match ["rect", "grid", "bend", "hDistort", "vDistort", "vertical", "values", "_pickedAnchor"].into_iter().find(|key| p.get(*key).is_some()) {
        Some(key) => Err(bad(cmd, format!("parameter `{key}` requires an inline warp (`warp`, `mesh` or `style`)"))),
        None => Ok(()),
    }
}

fn split(s: &mut Session, p: &Value, cmd: &str, how: Split) -> Result<Value> {
    let at = p.get("at").and_then(Value::as_array).and_then(|a| Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?]));
    if let Some(w) = inline_warp(cmd, p)? {
        // Only the canvas's inline warp uses a grid pick. Commands on a stored smart object
        // continue to take document coordinates.
        let picked = p.get("_pickedAnchor").and_then(Value::as_u64).and_then(|i| usize::try_from(i).ok());
        let out = split_warp_inner(&w, at, how, picked).ok_or_else(|| bad(cmd, "nothing to split or remove there"))?;
        return Ok(json!({"warp": out}));
    }
    refuse_inline_options(cmd, p)?;
    let (id, w, t) = stored_warp(s, cmd)?;
    let at_src = at.and_then(|a| t.inverse().map(|inv| hom_apply(&inv, a)));
    let out = split_warp(&w, at_src, how).ok_or_else(|| bad(cmd, "nothing to split or remove there"))?;
    let label = if matches!(how, Split::Remove) { "Remove Warp Split" } else { "Split Warp" };
    store_warp(s, label, id, &out, Pixels::Refresh)?;
    Ok(json!({"layer": id.0, "warp": out}))
}

/// The active smart object, its stored warp (none yet: the flat one over its contents) and its placement.
fn stored_warp(s: &Session, cmd: &str) -> Result<(LayerId, Warp, Homography)> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let id = st.active_layer.ok_or(EngineError::Other("no active layer".into()))?;
    let layer = st.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    let LayerContent::Smart(sm) = &layer.content else {
        return Err(bad(cmd, "pass the warp being edited (`warp`), or select a warped smart object"));
    };
    let w = sm.warp.clone().unwrap_or_else(|| {
        let b = layer.surface().map_or(Rect::EMPTY, Surface::content_bounds);
        let inv = crate::smart_cmds::placement(sm).inverse().unwrap_or(Homography::IDENTITY);
        let c = [hom_apply(&inv, [f64::from(b.x0), f64::from(b.y0)]), hom_apply(&inv, [f64::from(b.x1), f64::from(b.y1)])];
        Warp::none([c[0][0].min(c[1][0]), c[0][1].min(c[1][1]), c[0][0].max(c[1][0]), c[0][1].max(c[1][1])])
    });
    Ok((id, w, crate::smart_cmds::placement(sm)))
}

/// What [`store_warp`] does about the smart object's rendered pixels.
#[derive(Clone, Copy, PartialEq)]
enum Pixels {
    /// The warp changes nothing that is drawn: the cache, and the file's freshness stamp, stay as they are.
    Keep,
    /// Render again when the source allows; keep the cached pixels when it doesn't.
    Refresh,
    /// The warp puts pixels elsewhere, so the step is refused when the source can't be rendered again.
    Require,
}

/// Gives smart object `id` the warp `out`: one history step `label`.
fn store_warp(s: &mut Session, label: &str, id: LayerId, out: &Warp, pixels: Pixels) -> Result<()> {
    s.edit(label, |doc, _| {
        if let Some(Layer { content: LayerContent::Smart(sm), .. }) = doc.layer_mut(id) {
            sm.warp = Some(out.clone());
        }
        if pixels != Pixels::Keep {
            let refreshed = crate::smart_cmds::refresh(doc, id)?;
            if pixels == Pixels::Require {
                crate::smart_cmds::require_refresh(doc, id, refreshed)?;
            }
        }
        Ok(())
    })
}

/// `w` with split point `index` converted as it is seen through the placement `t`, so a stored warp's handles line up
/// where Warp mode puts them: an uneven scale, a skew or a perspective does not keep the lengths the alignment measures.
/// Points it leaves in place keep their stored values.
fn converted_as_placed(w: &Warp, index: usize, t: &Homography) -> Option<Warp> {
    let stored = w.mesh.as_ref()?;
    let placed = stored.map_points(|p| hom_apply(t, p));
    let mut out = Warp { mesh: Some(placed.clone()), ..w.clone() }.with_converted_anchor(index)?;
    let mesh = out.mesh.as_mut()?;
    if *mesh == placed {
        mesh.points.clone_from(&stored.points);
    } else {
        let inv = t.inverse()?;
        for (point, (was, kept)) in mesh.points.iter_mut().zip(placed.points.iter().zip(&stored.points)) {
            *point = if *point == *was { *kept } else { hom_apply(&inv, *point) };
        }
    }
    mesh.is_valid().then_some(out)
}

/// Edit › Transform › Convert Warp Anchor Point: switches a split point of the mesh between smooth and corner
/// ([`Warp::with_converted_anchor`]).
fn convert_anchor(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "edit.transform.convertWarpAnchorPoint";
    let at = match p.get("at") {
        None => None,
        Some(v) => {
            Some(v.as_array().and_then(|a| Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?])).ok_or_else(|| bad(CMD, "`at` must be a document point [x, y]"))?)
        }
    };
    let inline = inline_warp(CMD, p)?;
    if inline.is_none() {
        refuse_inline_options(CMD, p)?;
    }
    let picked = p.get("_pickedAnchor").and_then(Value::as_u64).and_then(|i| usize::try_from(i).ok()).filter(|_| at.is_none());
    if at.is_none() && picked.is_none() {
        return Err(bad(CMD, "pass `at`, the document point [x, y] of the split point to convert"));
    }
    let (stored, w, t) = match inline {
        Some(w) => (None, w, Homography::IDENTITY),
        None => stored_warp(s, CMD).map(|(id, w, t)| (Some(id), w, t))?,
    };
    // The split point nearest to `at`, measured in the document.
    let nearest = |at: [f64; 2]| {
        let mesh = w.mesh.as_ref().filter(|_| w.style == WarpStyle::Custom)?;
        let far = |i: usize| {
            let q = hom_apply(&t, mesh.points[i]);
            (q[0] - at[0]).hypot(q[1] - at[1])
        };
        (0..mesh.points.len()).filter(|&i| mesh.is_split_point(i)).min_by(|&a, &b| far(a).total_cmp(&far(b)))
    };
    let index = at.map_or(picked, nearest);
    let (index, out) =
        index.and_then(|i| Some((i, converted_as_placed(&w, i, &t)?))).ok_or_else(|| bad(CMD, "the warp has no split point to convert there"))?;
    if let Some(id) = stored {
        let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
        let locks = doc.effective_locks(id);
        if locks.position || locks.all {
            let name = doc.layer(id).map_or("", |l| l.name.as_str());
            return Err(EngineError::Other(format!("layer \"{name}\" is locked")));
        }
        // Smooth to corner moves nothing, and corner to smooth moves nothing that already lies on a line: only a
        // mesh that changes has to be drawn again (and needs the contents to do it).
        let pixels = if out.mesh != w.mesh { Pixels::Require } else { Pixels::Keep };
        store_warp(s, "Convert Warp Anchor Point", id, &out, pixels)?;
        return Ok(json!({"layer": id.0, "warp": out, "corner": out.is_corner(index)}));
    }
    Ok(json!({"warp": out, "corner": out.is_corner(index)}))
}

/// Square preset size. `"default"` is 1. Numbers outside 1..=64 are rejected, not clamped.
fn grid_size(cmd: &str, p: &Value) -> Result<usize> {
    let Some(v) = p.get("size").or_else(|| p.get("grid")) else {
        return Err(bad(cmd, "pass `size` (1, 3, 4, 5 or \"default\"), or `columns` and `rows`"));
    };
    if v.as_array().is_some() {
        return Err(bad(cmd, "pass `size` as a number or \"default\", \"3\", \"4\" or \"5\""));
    }
    let n = match v {
        Value::String(s) => match s.as_str() {
            "default" => 1,
            "3" | "3x3" => 3,
            "4" | "4x4" => 4,
            "5" | "5x5" => 5,
            _ => return Err(bad(cmd, "grid size must be default, 3, 4 or 5")),
        },
        Value::Number(num) => num.as_u64().ok_or_else(|| bad(cmd, "grid size must be a whole number from 1 to 64"))?,
        _ => return Err(bad(cmd, "grid size must be a number or default, 3, 4 or 5")),
    };
    if !(1..=64).contains(&n) {
        return Err(bad(cmd, "grid size must be from 1 to 64"));
    }
    Ok(n as usize)
}

/// The most columns or rows the Custom Grid Size dialog takes (the reference's 1…50).
const CUSTOM_GRID_MAX: u64 = 50;

/// The grid a call asks for, as (columns, rows): `columns` and `rows` together (Grid › Custom…,
/// whole numbers 1…50, refused outside, not clamped), or the square `size`.
fn grid_counts(cmd: &str, p: &Value) -> Result<(usize, usize)> {
    let (columns, rows) = (p.get("columns"), p.get("rows"));
    if columns.is_none() && rows.is_none() {
        let n = grid_size(cmd, p)?;
        return Ok((n, n));
    }
    if p.get("size").is_some() || p.get("grid").is_some() {
        return Err(bad(cmd, "pass either `size` or `columns` and `rows`, not both"));
    }
    let count = |key: &str, v: Option<&Value>| -> Result<usize> {
        let v = v.ok_or_else(|| bad(cmd, format!("pass `columns` and `rows` together (`{key}` is missing)")))?;
        match v.as_u64() {
            Some(n) if (1..=CUSTOM_GRID_MAX).contains(&n) => Ok(n as usize),
            _ => Err(bad(cmd, format!("`{key}` must be a whole number from 1 to {CUSTOM_GRID_MAX}"))),
        }
    };
    Ok((count("columns", columns)?, count("rows", rows)?))
}

/// Even `columns`×`rows` patches fitted to `w`. The surface stays; knots sit at `i/columns` across
/// and `j/rows` down. A corner point stays one where a new knot falls on it.
fn resize_warp(w: &Warp, columns: usize, rows: usize) -> Warp {
    let mesh = w.to_mesh(1, 1);
    let knots = |n: usize| -> Vec<f64> { (0..=n).map(|i| i as f64 / n as f64).collect() };
    Warp::custom(BezierMesh::fit(&|s, t| mesh.eval(s, t), knots(columns), knots(rows)), w.bounds).with_corners(&w.corners)
}

fn grid(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "edit.transform.warpGrid";
    let (columns, rows) = grid_counts(CMD, p)?;
    if let Some(w) = inline_warp(CMD, p)? {
        return Ok(json!({"warp": resize_warp(&w, columns, rows)}));
    }
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let id = st.active_layer.ok_or(EngineError::Other("no active layer".into()))?;
    let layer = st.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    let LayerContent::Smart(sm) = &layer.content else {
        return Err(bad(CMD, "pass the warp being edited (`warp`), or select a smart object"));
    };
    let w = sm.warp.clone().unwrap_or_else(|| {
        let b = layer.surface().map_or(Rect::EMPTY, Surface::content_bounds);
        // The layer's pixels back in source space, through the full placement (affine, or
        // Distort / Perspective).
        let r = rect_f(b);
        let c = [[r[0], r[1]], [r[2], r[1]], [r[2], r[3]], [r[0], r[3]]];
        let c = match crate::smart_cmds::placement(sm).inverse() {
            Some(inv) => c.map(|p| hom_apply(&inv, p)),
            None => c,
        };
        Warp::none(c.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])]))
    });
    let out = resize_warp(&w, columns, rows);
    s.edit("Warp Grid", |doc, _| {
        if let Some(Layer { content: LayerContent::Smart(sm), .. }) = doc.layer_mut(id) {
            sm.warp = Some(out.clone());
        }
        crate::smart_cmds::refresh(doc, id).map(|_| ())
    })?;
    Ok(json!({"layer": id.0, "warp": out}))
}

pub fn specs() -> Vec<CommandSpec> {
    const P: &str = r##"{"layer":id?,"rect":[x0,y0,x1,y1]? (source box; default = layer content/selection bounds; scalar targets use inline warp bounds when given, otherwise target/selection bounds, and preserve samples outside the box),"style":"custom|none|arc|arcLower|arcUpper|arch|bulge|shellLower|shellUpper|flag|wave|fish|rise|fisheye|inflate|squeeze|twist|cylinder","bend":%=50,"hDistort":%,"vDistort":%,"vertical":bool,"values":[left,bottom,right,top,topDepth,bottomDepth,wrap]? (cylinder: silhouettes and edges in document px, the ellipses' depths in half-axis units, wrap 0..1; horizontal only),"mesh":{"us":[0,…,1],"vs":[0,…,1],"points":[[x,y]…]} ((3c+1)×(3r+1) control points, row-major, document px; on a smart object `us`/`vs` span the source contents, so points equal to the placement are an identity warp even when it is skewed),"grid":[cols,rows]?,"warp":{full warp object}?,"interpolation":"bicubic|bilinear|nearest","stepName":"Warp|Free Transform"="Warp" (History step name; Free Transform's warp toggle sends "Free Transform"; any other value is refused),"move":[dx,dy]? (type layers only: moves the layer by whole document px in the same step, as `layer.translate` does, so a hidden or position-locked layer is refused; whole numbers sent as floats count; a cylinder's values are read before the move),"target":"pixels"|"mask"|"quickMask"|{"channel":i}|{"color":i}|{"colors":[i,…]}=Channels panel target (explicit layer without target transforms the layer; a linked mask follows the same targeting rules as Free Transform)} — on a type layer a style (cylinder included, or none) sets its Warp Text over the text box (`rect` is not used) and the type stays editable"##;
    const S: &str = r##"{"warp":{…}? (the warp being edited; returned split),"rect":[x0,y0,x1,y1]?,"style":str?,"mesh":{…}?,"grid":[cols,rows]? (with custom style),"bend":%?,"hDistort":%?,"vDistort":%?,"vertical":bool?,"values":[left,bottom,right,top,topDepth,bottomDepth,wrap]? (cylinder),"at":[x,y]? (document point; default = middle of the patch)} — pass only `at` or no options to edit the active smart object's warp; the other options require `warp`, `style` or `mesh`. A split adds only its own line: a 1×1 custom mesh (the Default grid, whose thirds are only guide lines) and a preset fitted as one patch are cut as they are, so splitWarpCrosswise on an identity custom warp returns a 2×2 mesh; without `at` its knots are at 0, 1/2 and 1, with `at` the new knots are where it points. A line is refused within 1 % of a patch's width or height from the box edge or another line, and at the 64-line limit: a crosswise split then adds only the other one, and with none to add a split fails ("nothing to split or remove there")."##;
    const G: &str = r##"{"warp":{…}? (the warp being edited; returned with the new mesh),"rect":[x0,y0,x1,y1]?,"size":n|"default"|"3"|"4"|"5" (square patches, 1..=64; 1 and "default" are the single-patch grid),"columns":n?,"rows":n? (Grid › Custom…: columns × rows patches, both together, whole numbers 1..=50, instead of `size`)} — without `warp`/`style`/`mesh`, edits the active smart object's warp. The surface is kept and the new lines are real splits at i/n."##;
    const C: &str = r##"{"at":[x,y] (document point; the split point nearest to it is converted),"warp":{…}? (the warp being edited; returned converted),"rect":[x0,y0,x1,y1]?,"mesh":{…}?,"grid":[cols,rows]?} — switches a split point, inside the grid or on its edge, between smooth (dragging a handle turns the opposite one, and inside the grid the crossing line's two handles too, by the same angle; a handle dragged onto its point turns none, and one dragged off its point only sends the opposite one straight across) and corner (the others stay); either way the two mesh points beside the dragged handle move with it, so the lines that cross there stay smooth (at a corner the dragged handle's own line may bend at the point); returns `corner`. Smooth to corner moves nothing, corner to smooth lines the handles up again. The corner points are the warp's `corners`, as [u,v] knots. Without `warp`, `mesh` or `style`, edits the active smart object's warp; a warp with no split point is refused."##;
    vec![
        CommandSpec {
            id: "edit.transform.warp",
            label: "Warp",
            menu: &["Edit", "Transform"],
            shortcut: None,
            params: P,
            enabled: |s| one_warp_target(s, "edit.transform.warp", &Value::Null),
            journal: true,
            run: |s, p| apply(s, p, "edit.transform.warp"),
        },
        CommandSpec {
            id: "layer.smartObjects.warp",
            label: "Warp",
            menu: &[],
            shortcut: None,
            params: P,
            enabled: |s| one_warp_target(s, "layer.smartObjects.warp", &Value::Null),
            journal: true,
            run: |s, p| apply(s, p, "layer.smartObjects.warp"),
        },
        CommandSpec {
            id: "edit.transform.splitWarpCrosswise",
            label: "Split Warp Crosswise",
            menu: &["Edit", "Transform"],
            shortcut: None,
            params: S,
            enabled: has_layer,
            journal: true,
            run: |s, p| split(s, p, "edit.transform.splitWarpCrosswise", Split::Crosswise),
        },
        CommandSpec {
            id: "edit.transform.splitWarpHorizontally",
            label: "Split Warp Horizontally",
            menu: &["Edit", "Transform"],
            shortcut: None,
            params: S,
            enabled: has_layer,
            journal: true,
            run: |s, p| split(s, p, "edit.transform.splitWarpHorizontally", Split::Horizontal),
        },
        CommandSpec {
            id: "edit.transform.splitWarpVertically",
            label: "Split Warp Vertically",
            menu: &["Edit", "Transform"],
            shortcut: None,
            params: S,
            enabled: has_layer,
            journal: true,
            run: |s, p| split(s, p, "edit.transform.splitWarpVertically", Split::Vertical),
        },
        CommandSpec {
            id: "edit.transform.removeWarpSplit",
            label: "Remove Warp Split",
            menu: &["Edit", "Transform"],
            shortcut: None,
            params: S,
            enabled: has_layer,
            journal: true,
            run: |s, p| split(s, p, "edit.transform.removeWarpSplit", Split::Remove),
        },
        CommandSpec {
            id: "edit.transform.convertWarpAnchorPoint",
            label: "Convert Warp Anchor Point",
            menu: &["Edit", "Transform"],
            shortcut: None,
            params: C,
            enabled: has_layer,
            journal: true,
            run: convert_anchor,
        },
        CommandSpec {
            id: "edit.transform.warpGrid",
            label: "Warp Grid",
            menu: &[],
            shortcut: None,
            params: G,
            enabled: has_layer,
            journal: true,
            run: |s, p| grid(s, p),
        },
    ]
}

#[cfg(test)]
mod tests;
#[cfg(test)]
#[path = "warp_smart_history_name_tests.rs"]
mod warp_smart_history_name_tests;

#[cfg(test)]
#[path = "warp_history_name_tests.rs"]
mod warp_history_name_tests;

#[cfg(test)]
#[path = "warp_split_default_grid_tests.rs"]
mod warp_split_default_grid_tests;

#[cfg(test)]
#[path = "warp_remove_split_default_grid_tests.rs"]
mod warp_remove_split_default_grid_tests;

#[cfg(test)]
#[path = "warp_pref_hard_edge_tests.rs"]
mod warp_pref_hard_edge_tests;

#[cfg(test)]
#[path = "warp_convert_anchor_tests.rs"]
mod warp_convert_anchor_tests;

#[cfg(test)]
#[path = "warp_custom_grid_tests.rs"]
mod warp_custom_grid_tests;

#[cfg(test)]
#[path = "warp_artboard_refused_tests.rs"]
mod warp_artboard_refused_tests;

#[cfg(test)]
#[path = "warp_several_targets_refused_tests.rs"]
mod warp_several_targets_refused_tests;

#[cfg(test)]
#[path = "warp_mixed_targets_refused_tests.rs"]
mod warp_mixed_targets_refused_tests;

#[cfg(test)]
#[path = "warp_generative_refused_tests.rs"]
mod warp_generative_refused_tests;
