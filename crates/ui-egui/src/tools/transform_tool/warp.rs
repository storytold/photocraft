use craft::behavior::EditEvents;
use craft::behavior::kurbo::{Point, Vec2};
use craft::draw::ui::transform::TransformEdit;
use craft::imaging::ui::warp::{CylinderValues, WarpMesh};

use super::begin::warps_type;
use super::{BezierMesh, PhotocraftApp, Warp, WarpStyle, json};
use crate::state::{SessionWarp, cylinder_moved};

/// Keeps the widget's point index tied to the knot layout it was picked on.
#[derive(Default)]
pub(super) struct GridSelection {
    knots: Option<(Vec<f64>, Vec<f64>)>,
    /// Gives the grid fresh widget memory when the old point indices no longer apply.
    pub(super) generation: u64,
    pub(super) picked: Option<usize>,
}

impl GridSelection {
    fn layout(warp: &SessionWarp) -> Option<(&[f64], &[f64])> {
        (!warp.on_type && warp.warp.style != WarpStyle::Cylinder).then_some((warp.mesh.us.as_slice(), warp.mesh.vs.as_slice()))
    }

    fn knots(&self) -> Option<(&[f64], &[f64])> {
        self.knots.as_ref().map(|(us, vs)| (us.as_slice(), vs.as_slice()))
    }

    pub(super) fn sync(&mut self, warp: Option<&SessionWarp>) {
        let layout = warp.and_then(Self::layout);
        if self.knots() != layout {
            self.knots = layout.map(|(us, vs)| (us.to_vec(), vs.to_vec()));
            self.generation += 1;
            self.picked = None;
        }
    }

    fn picked(&self, warp: &SessionWarp) -> Option<usize> {
        // A menu or control request can arrive before the next canvas pass.
        if self.knots() != Self::layout(warp) {
            return None;
        }
        self.picked
    }
}

/// Gives the session `warp` as its new warp (one `TransformEdit::Warp`), keeping whether it is on
/// a type layer, whether it replaces a stored warp, the box it was entered from and how far the arrow keys moved it
/// (`warp` is without that move). Over a stored warp that opened flat ([`SessionWarp::flat_over_stored`]) any other warp
/// is an edit, also a flat one; the opening warp itself, as a cancelled drag puts back, is none.
pub(super) fn set_warp(app: &mut PhotocraftApp, warp: Warp) {
    let nudged = app.ui.transform.as_ref().and_then(|t| t.session.warp()).map_or(Vec2::ZERO, |w| w.nudged);
    write_warp(app, warp, nudged, false);
}

/// How far the arrow keys moved the session's warp.
fn moved(app: &PhotocraftApp) -> Vec2 {
    app.ui.transform.as_ref().and_then(|t| t.session.warp()).map_or(Vec2::ZERO, |w| w.moved)
}

/// [`set_warp`] for Reset, which takes the arrow keys' move back too: an edit also when the warp opened with the very grid
/// Reset gives, and it stays one through later warps, such as a cancelled drag's.
pub(super) fn set_reset_warp(app: &mut PhotocraftApp, warp: Warp) {
    write_warp(app, warp, Vec2::ZERO, true);
}

/// The one place the warp glue writes the session's warp; `nudged` is the whole move of the arrow keys.
fn write_warp(app: &mut PhotocraftApp, warp: Warp, nudged: Vec2, reset: bool) {
    let now = app.nudge_bundle.now;
    let current = app.ui.transform.as_ref().and_then(|t| t.session.warp());
    let opened_flat = current.and_then(|w| w.flat_over_stored.clone());
    let replaces_stored = match &opened_flat {
        Some(opening) => reset || *opening != warp,
        None => current.is_some_and(|w| w.replaces_stored),
    };
    let flat_over_stored = opened_flat.filter(|_| !reset);
    let on_type = current.map_or_else(|| warps_type(app), |w| w.on_type);
    let warp = SessionWarp { replaces_stored, flat_over_stored, ..SessionWarp::new(warp, on_type) };
    if let Some(t) = app.ui.transform.as_mut() {
        let warp = warp.entered_from(t.changed_quad()).moved_by(nudged);
        t.session.apply(TransformEdit::Warp(warp), now);
        if let Some(pv) = app.transform_preview.as_mut() {
            pv.warp_grid.sync(t.session.warp());
        }
    }
}

/// The app's mesh of the framework's, which the arrow keys moved by `moved`: the same knots, and the control points
/// without that move.
fn bezier_of(mesh: &WarpMesh, moved: Vec2) -> BezierMesh {
    BezierMesh { us: mesh.us.clone(), vs: mesh.vs.clone(), points: mesh.points.iter().map(|p| [p.x - moved.x, p.y - moved.y]).collect() }
}

/// Applies the warp grid's edits of this pass: every value it reports becomes a Custom warp over
/// the box (a preset warp's first edit turns it Custom), and a cancelled drag puts back the mesh it
/// began on. `split` is whether the pass placed a split line
/// (`matches!(out.edit, Some(WarpEdit::Split { .. }))`): the armed Split tool is one-shot, so it
/// disarms. A pass with no events changes nothing, and a second pass of a frame has none, so it
/// applies nothing twice.
pub(crate) fn grid_edit(app: &mut PhotocraftApp, events: &EditEvents<WarpMesh>, split: bool) {
    let Some(b) = app.ui.transform.as_ref().and_then(|t| t.session.warp()).map(|w| w.warp.bounds) else { return };
    let mut applied = false;
    for event in events.iter() {
        // PLAN: the sheet says a `Cancel` keeps the session's warp, but `TransformSession::apply(Warp(..))` stores each Update, so the drag's start is restored from the event's `before` (as a Custom warp over the same mesh).
        let Some(mesh) = event.landed() else { continue };
        let moved = moved(app);
        set_warp(app, Warp::custom(bezier_of(mesh, moved), b));
        applied = true;
    }
    if split
        && applied
        && let Some(pv) = app.transform_preview.as_mut()
    {
        pv.split = None;
    }
}

/// Applies the cylinder's edits of this pass: every value it reports becomes the cylinder warp
/// over the box, and a cancelled drag puts back the values it began with. A pass with no events
/// changes nothing. A set of values that describe no cylinder is refused and the warp stays.
pub(crate) fn cylinder_edit(app: &mut PhotocraftApp, events: &EditEvents<CylinderValues>) {
    let Some(b) = app.ui.transform.as_ref().and_then(|t| t.session.warp()).map(|w| w.warp.bounds) else { return };
    for event in events.iter() {
        let Some(values) = event.landed() else { continue };
        let moved = moved(app);
        if let Some(warp) = Warp::cylinder(&cylinder_moved(*values, -moved).to_array(), b) {
            set_warp(app, warp);
        }
    }
}

/// How far (document units) an arrow key moves the open warp, and how far with Shift: the steps of the grid's picked
/// point and of Free Transform's box.
const NUDGE: f64 = 1.0;
const NUDGE_FAR: f64 = 10.0;

/// The document move of an arrow key whose direction on the canvas is `direction` in document space, at any zoom and
/// view rotation. `None` when the view gives it no direction.
pub(crate) fn nudge_step(direction: Vec2, far: bool) -> Option<Vec2> {
    let length = direction.hypot();
    (length.is_finite() && length > 0.0).then(|| direction * (if far { NUDGE_FAR } else { NUDGE } / length))
}

/// Moves the whole open warp by `by` document units: an arrow key with no point of the grid picked (#27831). It is an edit
/// of the session like a drag, so the preview follows it, Escape drops it and the commit applies it with the rest. Every
/// warp keeps its style, as in the reference application. Nothing moves while the warp is applied. Type layers move by
/// whole pixels, so over type the preview shows the whole move rounded ([`SessionWarp::moved_by`]), where the commit
/// puts the layer.
pub(crate) fn nudge_warp(app: &mut PhotocraftApp, by: Vec2, now: f64) {
    if app.transform_preview.as_ref().is_none_or(|pv| pv.committing.is_some()) {
        return;
    }
    app.nudge_bundle.now = now;
    let Some(t) = app.ui.transform.as_mut() else { return };
    let Some(warp) = t.session.warp().cloned() else { return };
    let to = warp.nudged + by;
    t.session.apply(TransformEdit::Warp(warp.moved_by(to)), now);
    app.ctx().request_repaint();
}

/// Where a preset style's bend handle sits ([`Warp::bend_handle`]) and how far it moves for one unit of Bend there
/// (from the bends either side), or `None` for a warp that is no preset (#22370).
pub(crate) fn bend_handle(w: &Warp) -> Option<(Point, Vec2)> {
    let at = |bend: f64| Warp { bend, ..w.clone() }.bend_handle().map(|[x, y]| Point::new(x, y));
    let here = at(w.bend)?;
    let (lo, hi) = ((w.bend - 1.0).max(-100.0), (w.bend + 1.0).min(100.0));
    let per_unit = (at(hi)? - at(lo)?) / (hi - lo);
    per_unit.is_finite().then_some((here, per_unit))
}

/// Applies the bend handle's edits of this pass: every bend it reports becomes the preset's Bend, the style and its
/// other values kept, and a cancelled drag puts back the bend it began with. A pass with no events changes nothing.
pub(crate) fn bend_edit(app: &mut PhotocraftApp, events: &EditEvents<f64>) {
    for event in events.iter() {
        let Some(&bend) = event.landed() else { continue };
        let Some(w) = app.ui.transform.as_ref().and_then(|t| t.session.warp()).map(|w| w.warp.clone()) else { return };
        if w.style.is_preset() {
            set_warp(app, Warp { bend, ..w });
        }
    }
}

/// The seven values of `w` when it is a cylinder.
pub(crate) fn cylinder_values(w: &Warp) -> Option<CylinderValues> {
    if w.style != WarpStyle::Cylinder {
        return None;
    }
    <[f64; 7]>::try_from(w.values.as_slice()).ok().map(CylinderValues::from_array)
}

/// Runs a warp-edit command against the mesh in the open Warp session and writes the mesh back.
pub fn edit_session_warp(app: &mut PhotocraftApp, id: &str, params: &serde_json::Value) -> Result<(), String> {
    let Some(w) = app.ui.transform.as_ref().and_then(|t| t.session.warp()).map(|w| w.warp.clone()) else { return Err("not warping".into()) };
    if warps_type(app) {
        return Err("Warp on type takes only the warp styles".into());
    }
    let mut p = if params.is_object() { params.clone() } else { json!({}) };
    if p.get("warp").is_none() {
        p["warp"] = serde_json::to_value(&w).map_err(|e| e.to_string())?;
        // The warp is without the arrow keys' move, so a document point on it is too.
        let moved = moved(app);
        let at = p.get("at").and_then(serde_json::Value::as_array).and_then(|at| Some([at.first()?.as_f64()? - moved.x, at.get(1)?.as_f64()? - moved.y]));
        if let Some(at) = at {
            p["at"] = json!(at);
        }
    }
    let r = app.session.execute(id, p).map_err(|e| e.to_string())?;
    let raw = r.get("warp").cloned().ok_or_else(|| "warp command returned no mesh".to_string())?;
    let nw: Warp = serde_json::from_value(raw).map_err(|e| e.to_string())?;
    set_warp(app, nw);
    Ok(())
}

/// Whether the open Warp grid's picked point is an inner anchor, where two split lines cross: the
/// reference enables Remove Warp Split only then (#12942). No pick, a handle, a corner or an edge
/// anchor of a split leave it greyed.
pub fn picked_inner_anchor(app: &PhotocraftApp) -> bool {
    let (Some(pv), Some(warp)) = (&app.transform_preview, app.ui.transform.as_ref().and_then(|t| t.session.warp())) else { return false };
    let Some(index) = pv.warp_grid.picked(warp) else { return false };
    // Each patch has three point steps per axis; the points run row by row.
    let nx = warp.mesh.us.len().saturating_sub(1) * 3 + 1;
    let ny = warp.mesh.vs.len().saturating_sub(1) * 3 + 1;
    let (x, y) = (index % nx, index / nx);
    x.is_multiple_of(3) && y.is_multiple_of(3) && x > 0 && x + 1 < nx && y > 0 && y + 1 < ny
}

/// Applies a split-warp command to the mesh being edited. Remove can use the grid's picked point
/// when no explicit `at` is supplied.
// PLAN: sheet note 8 says a split without `at` arms `pv.split`; the base splits at the box centre and the menu's callers rely on it, and tools-w27 does not name the command-to-`WarpSplit` function arming would need, so this keeps the base rule.
pub fn split(app: &mut PhotocraftApp, id: &str, at: Option<[f64; 2]>) -> Result<(), String> {
    let mut p = json!({});
    if let Some(a) = at {
        p["at"] = json!(a);
    } else if id == "edit.transform.removeWarpSplit"
        && let (Some(pv), Some(warp)) = (&app.transform_preview, app.ui.transform.as_ref().and_then(|t| t.session.warp()))
        && let Some(picked) = pv.warp_grid.picked(warp)
    {
        p["_pickedAnchor"] = json!(picked);
    }
    edit_session_warp(app, id, &p)
}

/// Whether `warp`, built over the box's frame `rect` and shown through the box at `quad`, is still the flat grid: its
/// points are those of the flat grid of the same patches over the frame, carried through the box's map.
pub(super) fn flat_in_box(warp: &Warp, rect: [f64; 4], quad: [[f64; 2]; 4]) -> bool {
    let Some(h) = photocraft_algo::transform::Homography::rect_to_quad(rect, quad) else { return false };
    let b = warp.bounds;
    let mesh = warp.to_mesh(1, 1);
    let over_rect = |s: f64, t: f64| [rect[0] + s * (rect[2] - rect[0]), rect[1] + t * (rect[3] - rect[1])];
    let flat = BezierMesh::fit(&over_rect, mesh.us.clone(), mesh.vs.clone());
    let tol = 1e-6 * ((b[2] - b[0]).abs() + (b[3] - b[1]).abs()).max(1.0);
    mesh.points.len() == flat.points.len()
        && mesh.points.iter().zip(&flat.points).all(|(p, q)| {
            let (x, y) = h.apply(q[0], q[1]);
            (p[0] - x).abs() <= tol && (p[1] - y).abs() <= tol
        })
}
