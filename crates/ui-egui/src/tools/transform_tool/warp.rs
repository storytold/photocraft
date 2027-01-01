use craft::behavior::EditEvents;
use craft::behavior::kurbo::{Point, Vec2};
use craft::draw::ui::transform::TransformEdit;
use craft::imaging::ui::warp::{CylinderValues, WarpEdit, WarpMesh};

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
    /// A press of the grid, the bend handle or the cylinder was running when the warp was last shown: the mouse button
    /// is down on a control, or its drag has not landed yet.
    pub(super) pressed: bool,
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
/// a type layer, whether it replaces a stored warp, the box it was entered from, its grid with no edits and how far the
/// arrow keys moved it (`warp` is without that move). Over a stored warp that opened flat
/// ([`SessionWarp::flat_over_stored`]) any other warp is an edit, also a flat one; the opening warp itself, as a
/// cancelled drag puts back, is none.
pub(super) fn set_warp(app: &mut PhotocraftApp, warp: Warp) {
    let nudged = nudged(app);
    write_warp(app, warp, nudged, false, None, None);
}

/// How far the arrow keys moved the session's warp.
fn moved(app: &PhotocraftApp) -> Vec2 {
    app.ui.transform.as_ref().and_then(|t| t.session.warp()).map_or(Vec2::ZERO, |w| w.moved)
}

/// The exact sum of the arrow keys' steps ([`SessionWarp::nudged`]).
fn nudged(app: &PhotocraftApp) -> Vec2 {
    app.ui.transform.as_ref().and_then(|t| t.session.warp()).map_or(Vec2::ZERO, |w| w.nudged)
}

/// [`set_warp`] for a warp that has no edits: its own grid is what later edits are told from. The arrow keys' move stays.
pub(super) fn set_flat_warp(app: &mut PhotocraftApp, warp: Warp) {
    let (flat, nudged) = (warp.to_mesh(1, 1), nudged(app));
    write_warp(app, warp, nudged, false, Some(flat), None);
}

/// [`set_warp`] for Reset, which takes the arrow keys' move back too: an edit also when the warp opened with the very grid
/// Reset gives, and it stays one through later warps, such as a cancelled drag's. Over a layer that is not type the warp
/// has no edits, as [`set_flat_warp`].
pub(super) fn set_reset_warp(app: &mut PhotocraftApp, warp: Warp) {
    let on_type = app.ui.transform.as_ref().and_then(|t| t.session.warp()).map_or_else(|| warps_type(app), |w| w.on_type);
    let flat = (!on_type).then(|| warp.to_mesh(1, 1));
    write_warp(app, warp, Vec2::ZERO, true, flat, None);
}

/// The one place the warp glue writes the session's warp; `nudged` is the whole move of the arrow keys and of drags
/// inside a preset. `shown` is the mesh the grid proposed, moved: kept to the last digit, since the grid ends a drag when
/// it gets another mesh back.
fn write_warp(app: &mut PhotocraftApp, warp: Warp, nudged: Vec2, reset: bool, flat: Option<BezierMesh>, shown: Option<&WarpMesh>) {
    let now = app.nudge_bundle.now;
    let current = app.ui.transform.as_ref().and_then(|t| t.session.warp());
    let flat = flat.or_else(|| current.map(|w| w.flat.clone()));
    let opened_flat = current.and_then(|w| w.flat_over_stored.clone());
    let replaces_stored = match &opened_flat {
        Some(opening) => reset || *opening != warp,
        None => current.is_some_and(|w| w.replaces_stored),
    };
    let flat_over_stored = opened_flat.filter(|_| !reset);
    let stored_source = current.is_some_and(|w| w.stored_source);
    let on_type = current.map_or_else(|| warps_type(app), |w| w.on_type);
    if let Some(t) = app.ui.transform.as_mut() {
        let flat = flat.unwrap_or_else(|| t.carried_grid(warp.bounds));
        let warp = SessionWarp { replaces_stored, flat_over_stored, stored_source, ..SessionWarp::new(warp, on_type) };
        let mut warp = warp.entered_from(t.changed_quad()).flat_at(flat).moved_by(nudged);
        if let Some(shown) = shown {
            warp.mesh = shown.clone();
        }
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

/// The mesh `edit` makes of the grid's `mesh`: the framework's own rule, with two changes. A drag inside a preset style
/// moves the whole mesh, as in the reference application, where the framework pulls the surface under the pointer
/// (#29968). A handle of a split point of `warp` turns the opposite one with it, and inside the grid the crossing line's
/// two (#28872), unless Convert Warp Anchor Point made the point a corner (#28381); the inward handle of an edge split
/// point has no opposite one and moves with the two points beside it.
pub(super) fn edited_mesh(warp: &Warp, mesh: &WarpMesh, edit: &WarpEdit) -> WarpMesh {
    if let WarpEdit::Surface { by, .. } = *edit
        && warp.style.is_preset()
    {
        let mut out = mesh.clone();
        out.points.iter_mut().for_each(|p| *p += by);
        return out;
    }
    if let WarpEdit::Point { index, by, .. } = *edit
        && let Some(dragged) = warp.drag_handle(&bezier_of(mesh, Vec2::ZERO), index, [by.x, by.y])
    {
        let mut out = mesh.clone();
        out.points = dragged.points.iter().map(|p| Point::new(p[0], p[1])).collect();
        return out;
    }
    mesh.edited(edit)
}

/// How far `mesh` is from where `warp` puts its own, when `warp` is a preset style and every point is moved alike: a
/// drag inside it, which is no edit of its shape.
fn preset_move(warp: &Warp, mesh: &WarpMesh) -> Option<Vec2> {
    const TOLERANCE: f64 = 1e-6;
    let own = warp.style.is_preset().then(|| SessionWarp::new(warp.clone(), false).mesh)?;
    if own.us != mesh.us || own.vs != mesh.vs || own.points.len() != mesh.points.len() {
        return None;
    }
    let by = *mesh.points.first()? - *own.points.first()?;
    mesh.points.iter().zip(&own.points).all(|(p, q)| (*p - *q - by).hypot() <= TOLERANCE).then_some(by)
}

/// Applies the warp grid's edits of this pass: every value it reports becomes a Custom warp over
/// the box (the first edit of a preset warp's points turns it Custom; a move of all of it keeps the style, #29968), and
/// a cancelled drag puts back the mesh it began on. `split` is whether the pass placed a split line
/// (`matches!(out.edit, Some(WarpEdit::Split { .. }))`): the armed Split tool is one-shot, so it
/// disarms. A pass with no events changes nothing, and a second pass of a frame has none, so it
/// applies nothing twice.
pub(crate) fn grid_edit(app: &mut PhotocraftApp, events: &EditEvents<WarpMesh>, split: bool) {
    let Some((b, corners)) = app.ui.transform.as_ref().and_then(|t| t.session.warp()).map(|w| (w.warp.bounds, w.warp.corners.clone())) else { return };
    let mut applied = false;
    for event in events.iter() {
        // PLAN: the sheet says a `Cancel` keeps the session's warp, but `TransformSession::apply(Warp(..))` stores each Update, so the drag's start is restored from the event's `before`: as a Custom warp over the same mesh, or, when that mesh is a uniform move of the preset's own, with the preset style kept and the move stored as the arrow keys' is.
        let Some(mesh) = event.landed() else { continue };
        let preset = app.ui.transform.as_ref().and_then(|t| t.session.warp()).map(|w| w.warp.clone());
        if let Some((warp, by)) = preset.and_then(|warp| preset_move(&warp, mesh).map(|by| (warp, by))) {
            write_warp(app, warp, by, false, None, Some(mesh));
            continue;
        }
        let (moved, nudged) = (moved(app), nudged(app));
        write_warp(app, Warp::custom(bezier_of(mesh, moved), b).with_corners(&corners), nudged, false, None, Some(mesh));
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
/// puts the layer. The key is lost, not kept, while a press of the grid, the bend handle or the cylinder runs: the
/// press applies every step of its drag to the warp it captured, so a move made meanwhile would be dropped by the next
/// step or by the cancel, and still be left as a step of the session.
pub(crate) fn nudge_warp(app: &mut PhotocraftApp, by: Vec2, now: f64) {
    if app.transform_preview.as_ref().is_none_or(|pv| pv.committing.is_some() || pv.warp_grid.pressed) || app.ctx().input(|i| i.pointer.primary_down()) {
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
    let warp = edited_warp(app, id, params)?;
    set_warp(app, warp);
    Ok(())
}

/// What a warp-edit command makes of the mesh in the open Warp session, or of `params`' own `warp`.
fn edited_warp(app: &mut PhotocraftApp, id: &str, params: &serde_json::Value) -> Result<Warp, String> {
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
    serde_json::from_value(raw).map_err(|e| e.to_string())
}

/// Whether the session's grid is a custom one of several patches: another grid size starts flat then, dropping its
/// edits (#27835). The Default grid and a preset style keep their shape instead.
fn starts_flat(w: &SessionWarp) -> bool {
    w.warp.style == WarpStyle::Custom && (w.mesh.us.len() > 2 || w.mesh.vs.len() > 2)
}

/// Whether points of the session's grid were moved off the flat grid.
fn grid_edited(w: &SessionWarp) -> bool {
    // A stored grid read from a file is flat to about this many pixels.
    const TOLERANCE: f64 = 1e-3;
    let flat = w.flat_grid();
    w.mesh.points.len() != flat.points.len()
        || w.mesh.points.iter().zip(&flat.points).any(|(p, q)| (p.x - q[0]).abs() > TOLERANCE || (p.y - q[1]).abs() > TOLERANCE)
}

/// Whether the session's grid already is the even `columns` × `rows` one.
fn has_grid(w: &SessionWarp, columns: usize, rows: usize) -> bool {
    let even = |knots: &[f64], n: usize| knots.len() == n + 1 && knots.iter().enumerate().all(|(i, k)| (k - i as f64 / n as f64).abs() < 1e-4);
    even(&w.mesh.us, columns) && even(&w.mesh.vs, rows)
}

/// Why the grid change to `columns` × `rows` cannot go ahead now: it has to ask, and another question is open
/// ([`crate::dialogs::warp_grid_prompt::blocked`]). `None` when it asks or goes ahead on its own.
pub(super) fn grid_refusal(app: &PhotocraftApp, columns: usize, rows: usize) -> Option<String> {
    let edited = app.ui.transform.as_ref().and_then(|t| t.session.warp()).filter(|w| starts_flat(w) && !has_grid(w, columns, rows)).is_some_and(grid_edited);
    if edited { crate::dialogs::warp_grid_prompt::blocked(app) } else { None }
}

/// The options bar's grid sizes and Custom Grid Size: an even `columns` × `rows` grid over the warp being edited, as
/// one step of the session. A grid with edits is replaced by a flat one, after asking
/// ([`crate::dialogs::warp_grid_prompt`]). Automation's pick is judged as `edit.transform.warpGrid`, whether or not
/// the question is shown.
pub(super) fn change_grid(app: &mut PhotocraftApp, columns: usize, rows: usize) -> Result<(), String> {
    let params = json!({ "columns": columns, "rows": rows });
    crate::dialogs::warp_grid_prompt::authorized(app, &params)?;
    let warp = app.ui.transform.as_ref().and_then(|t| t.session.warp()).filter(|w| starts_flat(w) && !has_grid(w, columns, rows));
    let Some(edited) = warp.map(grid_edited) else { return edit_session_warp(app, "edit.transform.warpGrid", &params) };
    if edited && crate::dialogs::warp_grid_prompt::ask(app, &params)? {
        return Ok(());
    }
    flat_warp_grid(app, &params)
}

/// Replaces the session's warp by the flat grid `params` (`edit.transform.warpGrid`'s) describe, as one step.
pub(crate) fn flat_warp_grid(app: &mut PhotocraftApp, params: &serde_json::Value) -> Result<(), String> {
    let flat = app.ui.transform.as_ref().and_then(|t| t.session.warp()).map(|w| Warp::custom(w.flat.clone(), w.warp.bounds)).ok_or("not warping")?;
    let mut params = params.clone();
    params["warp"] = serde_json::to_value(&flat).map_err(|e| e.to_string())?;
    let warp = edited_warp(app, "edit.transform.warpGrid", &params)?;
    set_flat_warp(app, warp);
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

/// Whether the open Warp grid's picked point is a split point, inside the grid or on its edge: what Convert Warp Anchor
/// Point takes (#28381).
pub fn picked_split_point(app: &PhotocraftApp) -> bool {
    let (Some(pv), Some(warp)) = (&app.transform_preview, app.ui.transform.as_ref().and_then(|t| t.session.warp())) else { return false };
    pv.warp_grid.picked(warp).is_some_and(|index| warp.warp.mesh.as_ref().is_some_and(|mesh| mesh.is_split_point(index)))
}

/// Applies a split-warp command to the mesh being edited. Remove and Convert Warp Anchor Point use
/// the grid's picked point when no explicit `at` is supplied.
// PLAN: sheet note 8 says a split without `at` arms `pv.split`; the base splits at the box centre and the menu's callers rely on it, and tools-w27 does not name the command-to-`WarpSplit` function arming would need, so this keeps the base rule.
pub fn split(app: &mut PhotocraftApp, id: &str, at: Option<[f64; 2]>) -> Result<(), String> {
    let mut p = json!({});
    if let Some(a) = at {
        p["at"] = json!(a);
    } else if matches!(id, "edit.transform.removeWarpSplit" | "edit.transform.convertWarpAnchorPoint")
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
