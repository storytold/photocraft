//! Selected path components and their Path Operations, as in Photoshop. Path Selection (A) clicks a
//! component to select it (⇧ adds or removes one, a click off every component deselects) and drags
//! the selected components. With components selected, Path Selection's Path Operations menu and
//! its keys (`+` Combine Shapes, `-` Subtract Front Shape) change their operation through
//! `path.setOperation`, one History step; with none selected, and always with the Pen tools (which
//! show no component selection), they set how the next path is added. The first component always
//! combines, so it keeps its operation. The selection is Direct Selection's: every anchor of a
//! selected component.

use egui::{Event, Key};
use photocraft_doc::{FillRule, Path, PathOp};
use photocraft_engine::{EngineError, Result as EngineResult};
use photocraft_geom::Point;
use serde_json::json;

use crate::PhotocraftApp;
use crate::direct_select::{DirectSelection, PathRef, active_paths};
use crate::state::Tool;

/// The Path Operations value of an operation, as the tools store it (`Join` belongs to its
/// component's first subpath; `pen_path_mode_op` and `shape_path_op` use the same names).
fn op_value(op: PathOp) -> &'static str {
    match op {
        PathOp::Combine | PathOp::Join => "combine",
        PathOp::Subtract => "subtract",
        PathOp::Intersect => "intersect",
        PathOp::Exclude => "exclude",
    }
}

/// The path Path Selection selects in: the targeted vector mask or the active shape layer's
/// path, else the Work Path (`active_paths`, front first).
fn target(app: &PhotocraftApp) -> Option<(PathRef, Path)> {
    active_paths(app).into_iter().next()
}

/// A Path Selection press on a shape layer, off every component of the targeted saved path:
/// the saved path is no longer the target, so the press and drag act on the shape (#13270).
/// A press on one of the saved path's components keeps it targeted.
pub(crate) fn untarget_saved_path_off(app: &mut PhotocraftApp, at: [f64; 2], tol: f64) {
    if let Some((r @ PathRef::Saved(_), path)) = target(app)
        && component_at(r, &path, at, tol).is_none()
    {
        app.ui.selected_path = None;
    }
}

/// Whether a press at `at` lands on a component of the path Path Selection already selects in.
pub(crate) fn on_target(app: &PhotocraftApp, at: [f64; 2], tol: f64) -> bool {
    target(app).is_some_and(|(r, path)| lands_on(r, &path, at, tol))
}

/// Whether a press at `at` lands on a component of `path`, which `r` names; one in a component's hole does not.
pub(crate) fn lands_on(r: PathRef, path: &Path, at: [f64; 2], tol: f64) -> bool {
    component_at(r, path, at, tol).is_some()
}

/// The selected components: their path and the first subpath of each, in order. With Direct
/// Selection, the components that have a selected anchor (#13219), on whichever path its marquee
/// reached. `None` with nothing selected, a selection on a path that is gone or locked, or another
/// tool (they show no selection, so they act on none), except during a press
/// that lent Path Selection (`DirectSelection::lent`).
pub(crate) fn selected(app: &PhotocraftApp) -> Option<(PathRef, Path, Vec<usize>)> {
    let (r, path) = selection_target(app)?;
    let heads = anchored_heads(app, &path);
    (!heads.is_empty()).then_some((r, path, heads))
}

/// The first subpath of each component of `path` that has a selected anchor, in order.
fn anchored_heads(app: &PhotocraftApp, path: &Path) -> Vec<usize> {
    let components = path.components();
    let mut heads: Vec<usize> =
        app.ui.direct_selection.anchors.iter().filter_map(|[s, _]| components.iter().find(|c| c.contains(s)).map(|c| c.start)).collect();
    heads.sort_unstable();
    heads.dedup();
    heads
}

/// The path the component selection is on, when it may be acted on: the checks `selected` makes
/// before it works out the components.
fn selection_target(app: &PhotocraftApp) -> Option<(PathRef, Path)> {
    let sel = &app.ui.direct_selection;
    if !sel.lent && !matches!(app.ui.tool, Tool::PathSelection | Tool::DirectSelection) {
        return None;
    }
    if !crate::direct_select::still_valid(app, sel) {
        return None;
    }
    let r = sel.target.filter(|r| *r != PathRef::Pen && crate::direct_select::writable(app, r))?;
    crate::direct_select::candidates(app).into_iter().find(|(p, _)| *p == r)
}

/// Deselects every component (and anchor), leaving the path itself as it is. Shared with Direct
/// Selection's Enter (#13208) and Delete Anchor Point's (#33466).
pub(crate) fn deselect_components(app: &mut PhotocraftApp) {
    app.ui.direct_selection = DirectSelection::default();
}

/// The [`selected`] components a Path Operations pick acts on: none during a press that lent Path Selection, whose tool
/// keeps the pick for its next path (#25463).
fn operated(app: &PhotocraftApp) -> Option<(PathRef, Path, Vec<usize>)> {
    selected(app).filter(|_| !app.ui.direct_selection.lent)
}

/// The operation every selected component has, for the menu's icon; `None` when they differ.
pub(crate) fn selected_op(app: &PhotocraftApp) -> Option<&'static str> {
    let (_, path, heads) = operated(app)?;
    let mut ops = heads.iter().filter(|h| **h < path.subpaths.len()).map(|h| op_value(path.effective_op(*h)));
    let first = ops.next()?;
    ops.all(|o| o == first).then_some(first)
}

/// A Path Operations pick (menu or key): the selected components take `op`. With none selected,
/// the tool keeps it for the next path; with Path Selection and components selected the tool's
/// own operation stays as it was, as measured in #13290 (Direct Selection, not measured, still sets
/// it). New Layer is not an operation a component can have: it only sets the tool. The first
/// component always combines (it is what the others act on), so it keeps its operation.
pub(crate) fn set_op(app: &mut PhotocraftApp, op: &str) -> Result<(), String> {
    if op == "newLayer" {
        crate::vector_ui::set_path_op(app, op);
        return Ok(());
    }
    let selection = operated(app);
    if !(app.ui.tool == Tool::PathSelection && selection.is_some()) {
        crate::vector_ui::set_path_op(app, op);
    }
    let Some((r, path, heads)) = selection else { return Ok(()) };
    let heads: Vec<usize> = heads.into_iter().filter(|h| *h != 0).collect();
    if heads.iter().all(|h| path.subpaths.get(*h).is_some_and(|s| op_value(s.op) == op)) {
        return Ok(());
    }
    let mut params = r.params(app);
    params["subpaths"] = json!(heads);
    params["op"] = json!(op);
    // Path Selection's pick is the reference's "Set Operation" step (#13290); Direct Selection's keeps its name.
    if app.ui.tool == Tool::PathSelection {
        params["stepName"] = json!("Set Operation");
    }
    run_selected_command(app, "path.setOperation", params)
}

fn run_selected_command(app: &mut PhotocraftApp, id: &str, params: serde_json::Value) -> Result<(), String> {
    run_keeping_selection(app, |app| app.run(id, params))
}

/// Runs `run`, a command on the selected components' path, and keeps the selection on the
/// revision it made.
fn run_keeping_selection(app: &mut PhotocraftApp, run: impl FnOnce(&mut PhotocraftApp) -> Result<serde_json::Value, String>) -> Result<(), String> {
    let selection = std::mem::take(&mut app.ui.direct_selection);
    let result = run(app);
    if result.is_ok() || crate::direct_select::still_valid(app, &selection) {
        crate::direct_select::keep_after_command(app, selection);
    }
    result.map(|_| ())
}

/// Runs `run`, a move of the path `r` the selected components are on, and keeps them selected:
/// the selection is rebound to the move's revision and re-signed, as the geometry changed (the
/// signature must hash the moved path, not the press-time one), so later unrelated edits keep it.
pub(crate) fn run_move(app: &mut PhotocraftApp, r: PathRef, run: impl FnOnce(&mut PhotocraftApp) -> Result<serde_json::Value, String>) -> Result<(), String> {
    let moved = run_keeping_selection(app, run);
    if moved.is_ok() {
        app.ui.direct_selection.signature = crate::direct_select::path_of(app, &r).map(|p| selection_signature(&p));
    }
    moved
}

/// The component of `path` under `at`: on its outline within `tol`, else inside it. The frontmost
/// (last) component wins. A layer's path (`r`) fills its open subpaths as if closed, so their inside counts too.
fn component_at(r: PathRef, path: &Path, at: [f64; 2], tol: f64) -> Option<std::ops::Range<usize>> {
    let components = path.components();
    if let Some(hit) = photocraft_vector::edit::hit(path, Point::new(at[0], at[1]), tol, &[]) {
        let s = match hit {
            photocraft_vector::edit::Hit::Anchor([s, _])
            | photocraft_vector::edit::Hit::Handle([s, _], _)
            | photocraft_vector::edit::Hit::Segment([s, _], _) => s,
        };
        return components.into_iter().find(|c| c.contains(&s));
    }
    components.into_iter().rev().find(|c| {
        // The path's fill rule over the component's flattened subpaths, as it is drawn: a hole in it is not inside.
        let (crossings, winding) = path
            .subpaths
            .get(c.clone())
            .unwrap_or_default()
            .iter()
            .filter(|s| s.closed || matches!(r, PathRef::Layer(_)))
            .map(|s| crossings(&photocraft_vector::flatten::flatten_subpath(s, 0.25).pts, at))
            .fold((0, 0), |(n, w), (crossings, winding)| (n + crossings, w + winding));
        match path.fill_rule {
            FillRule::NonZero => winding != 0,
            FillRule::EvenOdd => crossings % 2 == 1,
        }
    })
}

/// How many edges of the closed polygon `pts` a ray from `at` to the right crosses, and its winding number round `at`.
fn crossings(pts: &[(f64, f64)], at: [f64; 2]) -> (usize, i32) {
    let n = pts.len();
    (0..n)
        .filter_map(|i| {
            let (&(xi, yi), &(xj, yj)) = (pts.get(i)?, pts.get((i + 1) % n)?);
            let crosses = (yi > at[1]) != (yj > at[1]) && at[0] < (xj - xi) * (at[1] - yi) / (yj - yi) + xi;
            crosses.then_some(if yj > yi { 1 } else { -1 })
        })
        .fold((0, 0), |(n, w), step| (n + 1, w + step))
}

/// The structure a component selection's indices address: per-subpath identity (knot count and
/// geometry, in order — a reorder or a same-count swap is a structural change) plus the component
/// partition ([`photocraft_doc::Path::components`] ranges), so a same-count edit that merges
/// components with `PathOp::Join` clears the selection too. Operation-only edits that leave both
/// untouched (e.g. `path.setOperation` with subtract) keep it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SelectionSignature {
    /// Per-subpath identity: knot count and geometry, in order.
    subpaths: Vec<u64>,
    /// The component partition as `(start, end)` subpath ranges.
    components: Vec<(usize, usize)>,
}

/// The signature of `path` that a component selection binds to.
pub(crate) fn selection_signature(path: &photocraft_doc::Path) -> SelectionSignature {
    SelectionSignature {
        subpaths: path.subpaths.iter().map(subpath_id).collect(),
        components: path.components().into_iter().map(|c| (c.start, c.end)).collect(),
    }
}

/// A subpath's identity: its knot count and the knot geometry (anchors and handles). Deliberately
/// excludes the operation: `path.setOperation` on a whole component leaves the partition and the
/// geometry alone, and the selection stays meaningful.
fn subpath_id(sp: &photocraft_doc::vector::Subpath) -> u64 {
    let mut h = (sp.knots.len() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    for k in &sp.knots {
        for v in [k.anchor.x, k.anchor.y, k.in_ctrl.x, k.in_ctrl.y, k.out_ctrl.x, k.out_ctrl.y] {
            h = (h ^ v.to_bits()).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        }
    }
    h
}

/// How far off a component's outline a press still lands on it, in document pixels: 6 screen points.
pub(crate) fn press_tolerance(app: &PhotocraftApp) -> f64 {
    6.0 / f64::from(app.point_zoom().max(0.01))
}

/// Whether a Path Selection press at `at` would land on a component: of a shape layer there (the
/// press selects that layer first) or of the path it selects in. Where its cursor shows ⌥'s solid
/// arrow (#13295).
pub(crate) fn over_component(app: &PhotocraftApp, at: [f64; 2]) -> bool {
    let tol = press_tolerance(app);
    app.session.active().is_some_and(|st| crate::vector_ui::pick_shape_at(&st.doc, at, tol).is_some())
        || target(app).is_some_and(|(r, path)| component_at(r, &path, at, tol).is_some())
}

/// Path Selection's press at `at`: selects the component there (⇧ adds or removes it). Pressing a
/// selected component keeps the selection, so the drag moves all of it; pressing off every
/// component deselects, unless ⇧ is held. Whether the press landed on a component selected before it.
pub(crate) fn press(app: &mut PhotocraftApp, at: [f64; 2], shift: bool) -> bool {
    let tol = press_tolerance(app);
    let Some((r, path)) = target(app) else {
        app.ui.direct_selection = DirectSelection::default();
        return false;
    };
    let current = selected(app).filter(|(sr, ..)| *sr == r).map(|(.., heads)| heads).unwrap_or_default();
    let Some(hit) = component_at(r, &path, at, tol) else {
        if !shift {
            app.ui.direct_selection = DirectSelection::default();
        }
        return false;
    };
    let was_selected = current.contains(&hit.start);
    let heads: Vec<usize> = match (shift, was_selected) {
        (true, true) => current.into_iter().filter(|h| *h != hit.start).collect(),
        (true, false) => current.into_iter().chain([hit.start]).collect(),
        (false, true) => current,
        (false, false) => vec![hit.start],
    };
    select(app, r, &path, &heads);
    app.ui.direct_selection.lent = crate::direct_select::lender(app.ui.tool);
    was_selected
}

/// Selects the components of `path` (on `r`) that start at `heads`; none deselects.
fn select(app: &mut PhotocraftApp, r: PathRef, path: &Path, heads: &[usize]) {
    let components = path.components();
    let anchors = components
        .iter()
        .filter(|c| heads.contains(&c.start))
        .flat_map(|c| c.clone())
        .flat_map(|s| (0..path.subpaths.get(s).map_or(0, |sp| sp.knots.len())).map(move |k| [s, k]))
        .collect::<Vec<_>>();
    app.ui.direct_selection = if anchors.is_empty() {
        DirectSelection::default()
    } else {
        DirectSelection {
            target: Some(r),
            anchors,
            owner: crate::direct_select::Owner::current(app),
            signature: Some(selection_signature(path)),
            ..Default::default()
        }
    };
}

/// Do Edit › Copy and Cut act on path components (#7321, #33233): some are selected, on a path other than a Type
/// Path (which holds one subpath).
pub(crate) fn copies(app: &PhotocraftApp) -> bool {
    // The menus ask every frame: stop at the first selected anchor on a component rather than
    // working out every selected component as `selected` does.
    selection_target(app).is_some_and(|(r, path)| {
        let components = path.components();
        !matches!(r, PathRef::TypePath(_)) && app.ui.direct_selection.anchors.iter().any(|[s, _]| components.iter().any(|c| c.contains(s)))
    })
}

/// Edit › Copy with components selected: copies them (`path.copyComponents`), not the layer.
pub(crate) fn copy(app: &mut PhotocraftApp) -> EngineResult<serde_json::Value> {
    let (r, _, heads) =
        selected(app).filter(|(r, ..)| !matches!(r, PathRef::TypePath(_))).ok_or_else(|| EngineError::Other(tl!("no path components are selected").into()))?;
    let mut params = r.params(app);
    params["subpaths"] = json!(heads);
    // An image copied in another app before now is older than these components: read it first, so Paste
    // does not take it for a newer copy. A failed read leaves nothing to order against, and Copy removes
    // nothing, so it still copies (Paste reads again and pastes the components when they were copied last);
    // but a pixel Copy job still running finishes after these components and would win Paste: wait.
    if let Some(why) = app.session.clipboard_busy() {
        return Err(EngineError::Other(why));
    }
    let _ = app.import_os_clipboard();
    app.run_typed("path.copyComponents", params)
}

/// As [`copy`] orders its copy after an image copied in another app before now, but for Cut, which removes the
/// anchors from the path: an image that cannot be read for now would be read, and win, at Paste, and the cut
/// components would not come back with it. So a read that fails for now is an error; with no clipboard to
/// read at all there is nothing to order against. A pixel Copy job still running would win Paste too: wait.
fn settle_older_copies(app: &mut PhotocraftApp) -> EngineResult<()> {
    if let Some(why) = app.session.clipboard_busy() {
        return Err(EngineError::Other(why));
    }
    app.import_os_clipboard_before_copy().map(|_| ()).map_err(EngineError::Other)
}

/// Does Edit › Cut act on the path (#33233): where Copy does, and with a segment selected, which [`cut`]
/// refuses rather than taking the layer's pixels.
pub(crate) fn cuts(app: &PhotocraftApp) -> bool {
    copies(app) || segment_cut(app)
}

/// [`copies`] and [`cuts`] together, for the menu facts that ask both every frame: the selection's target
/// is looked up once when the components decide it.
pub(crate) fn copies_and_cuts(app: &PhotocraftApp) -> (bool, bool) {
    let copy = copies(app);
    (copy, copy || segment_cut(app))
}

/// A segment is selected on a path other than a Type Path: [`cut`] refuses it.
fn segment_cut(app: &PhotocraftApp) -> bool {
    app.ui.direct_selection.segment.is_some() && selection_target(app).is_some_and(|(r, _)| !matches!(r, PathRef::TypePath(_)))
}

/// Does `id`, `edit.copy` or `edit.cut`, act on the path rather than the layer's pixels.
pub(crate) fn takes(app: &PhotocraftApp, id: &str) -> bool {
    if id == "edit.cut" { cuts(app) } else { copies(app) }
}

/// Runs `id`, `edit.copy` or `edit.cut`, on the path; ask [`takes`] first.
pub(crate) fn copy_or_cut(app: &mut PhotocraftApp, id: &str) -> EngineResult<serde_json::Value> {
    if id == "edit.cut" { cut(app) } else { copy(app) }
}

/// The command [`cut`] runs.
pub(crate) const CUT: &str = "path.cutAnchors";

/// Edit › Cut with anchors or components selected (#33233): cuts them out of their path, not the layer's
/// pixels. A live shape asks first, as for Delete.
pub(crate) fn cut(app: &mut PhotocraftApp) -> EngineResult<serde_json::Value> {
    let (r, path) = selection_target(app)
        .filter(|(r, _)| !matches!(r, PathRef::TypePath(_)))
        .ok_or_else(|| EngineError::Other(tl!("no path components are selected").into()))?;
    if app.ui.transform.is_some() {
        return Err(EngineError::Other(tl!("Commit or cancel the transform first").into()));
    }
    let anchors = &app.ui.direct_selection.anchors;
    if anchors.is_empty() {
        return Err(EngineError::Other(tl!("Cutting a path segment is not supported yet. Select its anchor points instead.").into()));
    }
    // A cut of the whole path of a shape is refused, so there is nothing to ask.
    let some_left = anchors.len() < path.subpaths.iter().map(|sp| sp.knots.len()).sum();
    let mut params = r.params(app);
    params["anchors"] = json!(anchors);
    if some_left && let Some(asked) = crate::dialogs::live_shape_prompt::ask_edit_dialog(app, r, CUT, &params) {
        return match asked {
            Ok(id) => Ok(crate::menus::dialog_reply(id)),
            Err(_) => Err(EngineError::Other(tl!("Answer the open question first.").into())),
        };
    }
    run_cut(app, r, params)
}

/// Runs the cut `params` describe on `r`; the anchors left of the subpaths it cut
/// are selected then, as in the reference application, so a second Cut takes the rest of the path.
pub(crate) fn run_cut(app: &mut PhotocraftApp, r: PathRef, params: serde_json::Value) -> EngineResult<serde_json::Value> {
    settle_older_copies(app)?;
    let result = app.run_typed(CUT, params)?;
    let anchors = result.get("anchors").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
    let signature = crate::direct_select::path_of(app, &r).map(|p| selection_signature(&p));
    app.ui.direct_selection = DirectSelection { target: Some(r), anchors, owner: crate::direct_select::Owner::current(app), signature, ..Default::default() };
    Ok(result)
}

/// Does Edit › Paste add copied path components: they were copied after any pixels, a document is
/// open and no type is being edited.
pub(crate) fn pastes(app: &PhotocraftApp) -> bool {
    app.ui.text_edit.is_none() && app.session.active().is_some() && photocraft_engine::path_edit_cmds::components_copied_last(&app.session)
}

/// Edit › Paste of copied components: they are added in place to the path Path Selection edits
/// (the selected saved path, the targeted vector mask or the active shape layer's path, or the
/// Work Path), else to the Work Path, which they make when there is none, and selected, as in the
/// reference application. On a shape layer they become more of its components, not a new layer.
/// A locked or hidden layer path and a Type Path refuse them rather than handing them to the Work
/// Path.
pub(crate) fn paste(app: &mut PhotocraftApp) -> EngineResult<serde_json::Value> {
    let r = match target(app) {
        Some((PathRef::TypePath(_), _)) => return Err(EngineError::Other(tl!("a Type Path takes no pasted components").into())),
        Some((r, _)) if r != PathRef::Work => r,
        _ if app.ui.selected_path.as_deref() != Some("work") && uneditable_layer_path(app) => {
            return Err(EngineError::Other(tl!("the active layer's path is locked or hidden").into()));
        }
        _ => PathRef::Work,
    };
    let params = r.params(app);
    let result = app.run_typed("path.pasteComponents", params)?;
    let heads: Vec<usize> = result.get("subpaths").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
    if let Some(path) = crate::direct_select::path_of(app, &r).map(std::borrow::Cow::into_owned) {
        select(app, r, &path, &heads);
    }
    Ok(result)
}

/// The active layer's targeted vector mask, shape path or Type Path exists but cannot be edited, so it left
/// the active paths.
fn uneditable_layer_path(app: &PhotocraftApp) -> bool {
    crate::vector_ui::targeted_vector_mask(app)
        .or_else(|| crate::vector_ui::active_shape_path(app))
        .or_else(|| crate::vector_ui::active_type_path(app))
        .is_some_and(|(id, _)| !crate::direct_select::writable(app, &PathRef::Layer(id)))
}

/// The Work Path or saved path selected in the Paths panel, as a drawn path is, when Edit › Copy copies it rather than
/// the layer's pixels (#33960): with every tool but the shape tools, also with a pixel selection or a mask targeted.
fn copied_target(app: &PhotocraftApp) -> Option<(PathRef, &Path)> {
    let ui = &app.ui;
    if ui.text_edit.is_some() || ui.transform.is_some() || crate::vector_ui::is_shape_tool(ui.tool) {
        return None;
    }
    let st = app.session.active()?;
    // The panel's selection can still be another document's until the next `sync_views`.
    app.path_document.as_ref().filter(|(id, ..)| *id == st.doc.id)?;
    let (r, path) = match ui.selected_path.as_deref()? {
        "work" => (PathRef::Work, st.doc.work_path.as_ref()?),
        "layer" if !crate::vector_ui::active_path_is_saved(app) => return None,
        name => st.doc.paths.iter().enumerate().find(|(_, p)| p.name == name).map(|(i, p)| (PathRef::Saved(i), &p.path))?,
    };
    (!path.subpaths.is_empty()).then_some((r, path))
}

/// Does Edit › Copy copy the path selected in the Paths panel: not with components selected, which [`copies`] takes.
pub(crate) fn copies_target(app: &PhotocraftApp) -> bool {
    copied_target(app).is_some() && !copies(app)
}

/// Edit › Copy with a path selected in the Paths panel: copies all of it, or the components just pasted into it while
/// they are selected, whatever the tool.
pub(crate) fn copy_target(app: &mut PhotocraftApp) -> EngineResult<serde_json::Value> {
    let (r, path) = copied_target(app).ok_or_else(|| EngineError::Other(tl!("no path components are selected").into()))?;
    let selection = &app.ui.direct_selection;
    let mut heads = Vec::new();
    if selection.target == Some(r) && crate::direct_select::still_valid(app, selection) {
        heads = anchored_heads(app, path);
    }
    if heads.is_empty() {
        heads = path.components().into_iter().map(|c| c.start).collect();
    }
    let mut params = r.params(app);
    params["subpaths"] = json!(heads);
    // Ordered against pixels copied before, as in [`copy`].
    if let Some(why) = app.session.clipboard_busy() {
        return Err(EngineError::Other(why));
    }
    let _ = app.import_os_clipboard();
    app.run_typed("path.copyComponents", params)
}

/// Path Selection's drag by `d` with components selected on the path it edits: moves those
/// components, one History step. `None` with none or all of them selected: the whole path moves
/// instead, which keeps a live rectangle or ellipse live.
pub(crate) fn move_selected(app: &mut PhotocraftApp, d: [f64; 2]) -> Option<Result<(), String>> {
    let (r, _) = moving_selected(app)?;
    move_selected_with(app, d, move |app, id, mut params| {
        if drags_as_paths(app, r) {
            params["stepName"] = json!(DRAG_PATHS);
        }
        app.run(id, params)
    })
}

/// [`move_selected`], with `run` running its command: an arrow-key nudge runs it as part of its
/// run of nudges (`nudge_bundle`).
pub(crate) fn move_selected_with(
    app: &mut PhotocraftApp,
    d: [f64; 2],
    run: impl FnOnce(&mut PhotocraftApp, &str, serde_json::Value) -> Result<serde_json::Value, String>,
) -> Option<Result<(), String>> {
    let (r, _) = moving_selected(app)?;
    let mut params = r.params(app);
    params["anchors"] = json!(app.ui.direct_selection.anchors);
    params["move"] = json!(d);
    Some(run_move(app, r, |app| run(app, "path.moveAnchors", params)))
}

/// Gives back `selection`, taken out of the app before a move of the whole path, as
/// [`run_selected_command`] does for a move of some of it: re-signed for the moved path when the
/// move worked. Without it the next press finds nothing selected and a repeated drag of the same
/// components acts differently (⇧'s lock needs a selected component).
pub(crate) fn keep_selection_after_move(app: &mut PhotocraftApp, mut selection: DirectSelection, moved: bool) {
    if moved {
        let Some(r) = selection.target else { return };
        selection.signature = crate::direct_select::path_of(app, &r).map(|p| selection_signature(&p));
    } else if !crate::direct_select::still_valid(app, &selection) {
        return;
    }
    crate::direct_select::keep_after_command(app, selection);
}

/// Path Selection's ⌥-drag by `d` (#13280): copies of the selected components, moved by `d`, go
/// last in the path they are in (a shape layer's copies stay in that layer); the sources stay and
/// the copies become the selection. One History step, "Duplicate Paths". `None` with no component
/// selected on the path Path Selection edits.
pub(crate) fn duplicate_selected(app: &mut PhotocraftApp, d: [f64; 2]) -> Option<Result<(), String>> {
    let (r, mut path, anchors) = duplicating_selected(app)?;
    // Where the copies land: the command copies the same way.
    let copies = photocraft_vector::edit::duplicate_subpaths(&mut path, &anchors, d);
    let mut params = r.params(app);
    params["anchors"] = json!(anchors);
    params["move"] = json!(d);
    params["duplicate"] = json!(true);
    params["stepName"] = json!("Duplicate Paths");
    let duplicated = run_selected_command(app, "path.moveAnchors", params);
    if duplicated.is_ok()
        && let Ok(copies) = copies
    {
        let signature = crate::direct_select::path_of(app, &r).map(|p| selection_signature(&p));
        app.ui.direct_selection =
            DirectSelection { target: Some(r), anchors: copies, owner: crate::direct_select::Owner::current(app), signature, ..Default::default() };
    }
    Some(duplicated)
}

/// The path [`duplicate_selected`] copies components of and every anchor of the selected
/// components, ordered by subpath and knot.
fn duplicating_selected(app: &PhotocraftApp) -> Option<(PathRef, Path, Vec<[usize; 2]>)> {
    let (r, path, heads) = selected(app)?;
    if target(app).map(|(t, _)| t) != Some(r) {
        return None;
    }
    let anchors: Vec<[usize; 2]> = path
        .components()
        .into_iter()
        .filter(|c| heads.contains(&c.start))
        .flatten()
        .flat_map(|s| (0..path.subpaths.get(s).map_or(0, |sp| sp.knots.len())).map(move |k| [s, k]))
        .collect();
    (!anchors.is_empty()).then_some((r, path, anchors))
}

/// The path [`duplicate_selected`] leaves after a drag by `d`, for the drag's live preview.
pub(crate) fn duplicated_selected(app: &PhotocraftApp, d: [f64; 2]) -> Option<(PathRef, Path)> {
    let (r, mut path, anchors) = duplicating_selected(app)?;
    photocraft_vector::edit::duplicate_subpaths(&mut path, &anchors, d).ok()?;
    Some((r, path))
}

/// The History step of a Path Selection drag, as the reference names it (#13290).
pub(crate) const DRAG_PATHS: &str = "Drag Paths";

/// Whether a Path Selection drag of `r` records [`DRAG_PATHS`]: the reference was measured on saved
/// paths and shape layers; the Work Path and a vector mask keep their own names.
pub(crate) fn drags_as_paths(app: &PhotocraftApp, r: PathRef) -> bool {
    match r {
        PathRef::Saved(_) => true,
        PathRef::Layer(id) => app
            .session
            .active()
            .and_then(|st| st.doc.layer(photocraft_doc::LayerId(id)))
            .is_some_and(|l| matches!(l.content, photocraft_doc::LayerContent::Shape(_))),
        PathRef::Work | PathRef::TypePath(_) | PathRef::Pen => false,
    }
}

/// `path` after an ⌥-drag by `d` pressed at `at` with no component selected: the component under `at` within `tol` is
/// copied, as the release copies it once it has selected that component (#13280). `None` off every component.
pub(crate) fn duplicated_at(r: PathRef, path: &Path, at: [f64; 2], tol: f64, d: [f64; 2]) -> Option<Path> {
    let hit = component_at(r, path, at, tol)?;
    let anchors: Vec<[usize; 2]> = hit.flat_map(|s| (0..path.subpaths.get(s).map_or(0, |sp| sp.knots.len())).map(move |k| [s, k])).collect();
    let mut copied = path.clone();
    photocraft_vector::edit::duplicate_subpaths(&mut copied, &anchors, d).ok()?;
    Some(copied)
}

/// The path [`move_selected`] moves components of, with some but not all of them selected.
/// Whether a move would take only some of the targeted path's components ([`move_selected`]): a component selection
/// on another path doesn't count.
pub(crate) fn moves_some(app: &PhotocraftApp) -> bool {
    moving_selected(app).is_some()
}

fn moving_selected(app: &PhotocraftApp) -> Option<(PathRef, Path)> {
    let (r, path, heads) = selected(app)?;
    (target(app).map(|(t, _)| t) == Some(r) && heads.len() < path.components().len()).then_some((r, path))
}

/// The selected components' subpath indices, in order.
fn selected_subpaths(path: &Path, heads: &[usize]) -> Vec<usize> {
    path.components().into_iter().filter(|c| heads.contains(&c.start)).flatten().collect()
}

/// The selected components' box `[x0, y0, x1, y1]` (their outline, document pixels) and their path: what
/// Properties shows and edits for them (#13296). `None` with no component selected, or for a Type Path's, which
/// `path.transform` does not reach.
pub(crate) fn selected_bounds(app: &PhotocraftApp) -> Option<(PathRef, [f64; 4])> {
    let (r, path, heads) = selected(app).filter(|(r, ..)| !matches!(r, PathRef::TypePath(_)))?;
    let mut picked = path.clone();
    picked.subpaths = selected_subpaths(&path, &heads).into_iter().map(|s| path.subpaths[s].clone()).collect();
    let b = crate::vector_ui::outline_bounds(&picked)?;
    let end = |from: f64, to: f64| if to - from > crate::layer_props_ui::FLAT { to } else { from };
    Some((r, [b.x0, b.y0, end(b.x0, b.x1), end(b.y0, b.y1)]))
}

/// Maps the selected components through `matrix` (`[a, b, c, d, e, f]`), each anchor with its handles, in one History
/// step (`path.transform` with `anchors`), keeping them selected (#13296). `None` with no component selected, or for a
/// Type Path's: `path.transform` would reach the layer's vector mask instead.
pub(crate) fn transform_selected(app: &mut PhotocraftApp, matrix: [f64; 6]) -> Option<Result<(), String>> {
    let (r, path, heads) = selected(app).filter(|(r, ..)| !matches!(r, PathRef::TypePath(_)))?;
    let anchors: Vec<[usize; 2]> = selected_subpaths(&path, &heads).into_iter().flat_map(|s| (0..path.subpaths[s].knots.len()).map(move |k| [s, k])).collect();
    let mut params = r.params(app);
    params["anchors"] = json!(anchors);
    params["matrix"] = json!(matrix);
    if let PathRef::Layer(id) = r
        && crate::vector_ui::targeted_vector_mask(app).is_some_and(|(mask, _)| mask == id)
    {
        params["vectorMask"] = json!(true);
    }
    let result = run_selected_command(app, "path.transform", params);
    if result.is_ok() {
        // The geometry changed: re-sign the selection, as `move_selected` does, so it stays.
        app.ui.direct_selection.signature = crate::direct_select::path_of(app, &r).map(|p| selection_signature(&p));
    }
    Some(result)
}

/// The path [`move_selected`] leaves after a drag by `d`, for the drag's live preview: the
/// selected components moved with their handles, as `path.moveAnchors` moves them.
pub(crate) fn moved_selected(app: &PhotocraftApp, d: [f64; 2]) -> Option<(PathRef, Path)> {
    let (r, mut path) = moving_selected(app)?;
    photocraft_vector::edit::move_anchors(&mut path, &app.ui.direct_selection.anchors, d).ok()?;
    Some((r, path))
}

/// Do `+` and `-` pick a Path Operation with `tool`? The tools whose options bar has the menu.
fn has_keys(tool: Tool) -> bool {
    matches!(tool, Tool::Pen | Tool::FreeformPen | Tool::CurvaturePen | Tool::PathSelection)
}

/// Consumes this frame's `+` (Combine Shapes) and `-` (Subtract Front Shape) presses while a tool
/// with the Path Operations menu is active, as in Photoshop. `+` is ⇧= on many layouts and the
/// keypad's key on all, so ⇧ is allowed; with these tools ⇧+ / ⇧− step no blend mode.
pub fn handle_keys(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if !has_keys(app.ui.tool) {
        return;
    }
    let ops: Vec<&str> = ctx.input_mut(|i| {
        let mut out = Vec::new();
        i.events.retain(|e| match e {
            Event::Key { key, pressed: true, modifiers, .. } if !modifiers.command && !modifiers.ctrl && !modifiers.alt => {
                let op = match key {
                    Key::Plus => "combine",
                    Key::Equals if modifiers.shift => "combine",
                    Key::Minus => "subtract",
                    _ => return true,
                };
                out.push(op);
                false
            }
            _ => true,
        });
        out
    });
    for op in ops {
        if let Err(e) = set_op(app, op) {
            app.ui.status = e;
            app.ui.status_error = true;
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "path_selection_enter_escape_tests.rs"]
mod path_selection_enter_escape_tests;

#[cfg(test)]
#[path = "path_selection_nudge_tests.rs"]
mod path_selection_nudge_tests;

#[cfg(test)]
#[path = "path_selection_delete_key_tests.rs"]
mod path_selection_delete_key_tests;

#[cfg(test)]
#[path = "path_selection_copy_paste_tests.rs"]
mod path_selection_copy_paste_tests;

#[cfg(test)]
#[path = "path_selection_alt_duplicate_tests.rs"]
mod path_selection_alt_duplicate_tests;

#[cfg(test)]
#[path = "path_selection_history_names_tests.rs"]
mod path_selection_history_names_tests;
