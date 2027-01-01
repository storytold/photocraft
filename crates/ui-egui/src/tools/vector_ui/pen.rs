use craft::behavior::kurbo::Point;
use craft::draw::ui::{EditSubpath, Knot, KnotRef, VectorMode};
use photocraft_engine::vector_cmds::path_json;

use super::options::selected_shape;
use super::path_ops::{targeted_vector_mask, targeted_vector_mask_id, work_path_shown};
use super::shapes::{fill_param, stroke_param};
use super::{Document, LayerContent, Path, PenPath, PhotocraftApp, Resumed, Tool, ToolOptions, Value, json};

// ---------------------------------------------------------------------------------------------
// Pen

/// The framework's knot for a document knot.
fn edit_knot(k: &photocraft_doc::Knot) -> Knot {
    Knot::new(Point::new(k.anchor.x, k.anchor.y), Point::new(k.in_ctrl.x, k.in_ctrl.y), Point::new(k.out_ctrl.x, k.out_ctrl.y), k.smooth)
}

/// The document's knot for a framework knot.
fn doc_knot(k: &Knot) -> photocraft_doc::Knot {
    let pt = |q: Point| photocraft_geom::Point::new(q.x, q.y);
    photocraft_doc::Knot { anchor: pt(k.anchor), in_ctrl: pt(k.in_ctrl), out_ctrl: pt(k.out_ctrl), smooth: k.smooth }
}

/// The Pen path being drawn as a document path (one subpath, closed as the draft is), so ⌘/Ctrl (Direct Selection)
/// can edit it in place while drawing (#4022) and the commit sends it to the engine with `path_json`.
pub(crate) fn pen_path(pen: &PenPath) -> Path {
    let knots = pen.draft.knots.iter().map(doc_knot).collect();
    Path::new(vec![photocraft_doc::vector::Subpath { closed: pen.draft.closed, knots, op: Default::default() }])
}

pub fn cancel_stale(app: &mut PhotocraftApp) -> bool {
    cancel_stale_pen(app);
    !app.ui.pen.as_ref().is_some_and(|p| p.commit_failed && p.owner.as_ref().is_some_and(|o| !o.valid(app)))
}

pub fn pen_commit(app: &mut PhotocraftApp, closed: bool) -> bool {
    try_pen_commit(app, closed).is_ok()
}

/// Deselect and hide the Work Path a finished path just went into. Callers check that it did
/// ([`try_pen_commit`] tells): a draft drawn into a vector mask leaves the Work Path selected without
/// changing it.
pub(super) fn deselect_finished_work_path(app: &mut PhotocraftApp) {
    if app.ui.selected_path.as_deref() == Some("work") {
        super::deselect_loaded_path(app, "work");
    }
}

/// Whether ↩ with the Freeform Pen now follows a stroke into the Work Path. The stroke was committed
/// on release, so there is no draft to finish: as in Photoshop, ↩ deselects the Work Path and the
/// next stroke replaces it instead of joining it (#12833). Once per stroke: in any other case (not
/// measured) ↩ changes nothing here: the Work Path selected in the Paths panel or after Undo or
/// Redo, a saved path or a layer's path, or a ⌥-click trace still being drawn, which keeps its own ↩.
pub(super) fn freeform_enter_armed(app: &PhotocraftApp) -> bool {
    let ready = app.ui.freeform_enter_ready;
    let after_stroke = app.session.active().is_some_and(|st| ready == Some((st.doc.id, st.revision)) && st.doc.work_path.is_some());
    after_stroke && app.ui.tool == Tool::FreeformPen && app.ui.pen.is_none() && app.ui.selected_path.as_deref() == Some("work")
}

/// ↩ the Freeform Pen took while [`freeform_enter_armed`]: deselects the Work Path.
pub(super) fn freeform_enter(app: &mut PhotocraftApp) {
    if freeform_enter_armed(app) {
        app.ui.freeform_enter_ready = None;
        deselect_finished_work_path(app);
    }
}

/// Whether Esc with the Freeform Pen now acts on the Work Path (#33955): it is selected, drawn and what the next stroke
/// joins, with no trace waiting. A saved path, a layer's path and a targeted vector mask were not measured.
pub(crate) fn freeform_escapes_work_path(app: &PhotocraftApp) -> bool {
    app.ui.tool == Tool::FreeformPen
        && app.ui.pen.is_none()
        && app.ui.selected_path.as_deref() == Some("work")
        && app.session.active().is_some_and(|st| st.doc.work_path.is_some() && super::overlay::paths_shown(app, Some(st.doc.id)))
        && super::path_ops::targeted_vector_mask_id(app).is_none()
}

/// Esc while [`freeform_escapes_work_path`]: the first hides the anchors and keeps the path selected, the next deselects
/// it as ↩ after a stroke does. Neither adds a History step.
pub(crate) fn freeform_escape(app: &mut PhotocraftApp) {
    if crate::direct_select::work_anchors_hidden(app) {
        app.ui.freeform_enter_ready = None;
        app.ui.direct_selection = Default::default();
        deselect_finished_work_path(app);
    } else {
        let escape_work = app.session.active().map(|st| (st.doc.id, st.revision));
        app.ui.direct_selection = crate::direct_select::DirectSelection { escape_work, ..Default::default() };
    }
}

/// Finish the draft as [`pen_commit`] does. `Some` says whether the path went into the active
/// document's Work Path, even one the same as before; `None` when no draft was finished in this
/// document: there was none, or a stale one was committed to another document or dropped. On failure
/// the draft stays as it was, marked `commit_failed`, and the error is shown and returned.
pub(super) fn try_pen_commit(app: &mut PhotocraftApp, closed: bool) -> Result<Option<bool>, String> {
    // This is an explicit commit request; passive frame reconciliation never clears this flag.
    let mut retried = None;
    if let Some(pen) = app.ui.pen.as_mut()
        && std::mem::take(&mut pen.commit_failed)
    {
        retried = pen.owner.as_ref().map(|o| o.document);
    }
    if cancel_stale_pen(app) {
        // A refused path finished from another document is finished, not interrupted.
        app.interrupted_pens.retain(|p| Some(p.document()) != retried);
        return if app.ui.pen.is_none() { Ok(None) } else { Err(app.ui.status.clone()) };
    }
    let Some(mut pen) = app.ui.pen.take() else { return Ok(None) };
    if app.ui.direct_selection.target == Some(crate::direct_select::PathRef::Pen) {
        // Its anchors are no longer the Pen's: the committed path is another path.
        app.ui.direct_selection = Default::default();
    }
    let original = pen.clone();
    let draft = super::pen_resume::draft_before_finish(&pen);
    // The draft is the one source of `closed`: the request closes it for the commit only.
    pen.draft.closed |= closed;
    let before = super::pen_resume::current_doc(app);
    let into_work_path = match commit_path_named(app, &pen, closed, pen.freeform_origin) {
        Ok(into_work_path) => into_work_path,
        Err(e) => {
            app.ui.pen = Some(PenPath { commit_failed: true, ..original });
            app.ui.status = e.clone();
            app.ui.status_error = true;
            return Err(e);
        }
    };
    app.ui.pen_doc = None;
    super::host::release_draft(app);
    // Undo back to this finish gives the path back to the Pen (`pen_resume_on_undo`).
    super::pen_resume::remember_finish(app, draft, &before);
    Ok(Some(into_work_path))
}

/// Commit a finished Pen, Freeform Pen or Curvature Pen path, as one History step: in Shape mode a
/// new shape layer, or with a Path Operation other than New Layer a subpath of the selected shape
/// layer; in Path mode a subpath of the targeted vector mask, else of the selected path or a new
/// work path. An added subpath takes the options bar's Path Operation (#1397). `Some` says whether
/// the path went into the Work Path; `None` when the document refused it, with the reason in the
/// status bar.
///
/// The Freeform history override applies to document paths and new or continued shape layers only.
fn commit_path_current(app: &mut PhotocraftApp, pen: &PenPath, closed: bool, freeform: bool) -> Option<bool> {
    let shape_mode = app.ui.tool_options.vector_mode == VectorMode::Shape;
    // One anchor is no path, in either mode, unless it is what is left of a path a save put into the document.
    if pen.draft.knots.len() < 2 && !pen.saved {
        return Some(false);
    }
    let path = path_json(&pen_path(pen));
    let op = pen_path_op(&app.ui.tool_options);
    let into_shape = op.and_then(|_| selected_shape(&app.session)).map(|id| id.0);
    let mut into_work_path = false;
    let r = if let Some(r) = commit_resumed_on_layer(app, pen, &path, closed, freeform) {
        r
    } else if let (Some(op), Some(layer), true) = (op, into_shape, shape_mode) {
        // The selected shape layer keeps its fill and stroke; the new component cuts, intersects…
        app.run("shape.create", json!({"kind": "path", "path": path, "addTo": layer, "op": op, "useAlignedRendering": app.ui.tool_options.align_edges}))
    } else if shape_mode {
        // An open path is filled to its chord and stays open, as in Photoshop (#12839).
        let fill = fill_param(app);
        let stroke = if closed { stroke_param(app) } else { super::shapes::open_pen_stroke_param(app) };
        app.run("shape.create", json!({"kind": "path", "path": path, "fill": fill, "stroke": stroke, "useAlignedRendering": app.ui.tool_options.align_edges, "historyName": freeform.then_some("Freeform Pen")}))
    } else if let Some((name, p)) =
        pen.resumes.as_ref().and_then(|r| app.session.active().and_then(|st| with_resumed_subpath(&st.doc, r, &path)).map(|p| (r.path.clone(), p)))
    {
        // The resumed subpath, carried on, takes its old place: one step, no second subpath.
        into_work_path = name == "work";
        let label = match live_finish(app, pen) {
            // #12890: a live Work Path draft's clicks are History steps of their own, so ↩ and Esc add none; the finish
            // records only what the path does not hold yet.
            Some(LiveFinish::Skip) => {
                app.ui.selected_path_saved = name == "layer";
                app.ui.selected_path = Some(name);
                return Some(into_work_path);
            }
            Some(LiveFinish::Close) => Some("Close Path"),
            Some(LiveFinish::Rest) => None,
            None => freeform.then_some("Freeform Pen"),
        };
        let saved = name == "layer";
        // A bare "layer" cannot name the saved path in the command's answer when the layer has no path of its own.
        let mut params = json!({"name": name, "path": p, "historyName": label});
        if saved {
            params["saved"] = json!(true);
        }
        app.run("path.set", params).inspect(|_| {
            app.ui.selected_path_saved = saved;
            app.ui.selected_path = Some(name);
        })
    } else if let Some((id, existing)) = targeted_vector_mask(app) {
        // A targeted vector mask takes the new subpath (#196), as in Photoshop.
        let mut p = path_json(&existing);
        if let (Some(subs), Some(new)) = (p.get_mut("subpaths").and_then(Value::as_array_mut), path.get("subpaths").and_then(Value::as_array)) {
            subs.extend(new.iter().cloned().map(|mut sp| {
                sp["op"] = json!(op.unwrap_or("combine"));
                sp
            }));
        }
        app.run("layer.vectorMask.edit", json!({"layer": id, "path": p}))
    } else {
        // Photoshop adds the new subpath to the path selected in the Paths panel, which is the
        // Work Path right after drawing one, so path after path builds up there (#4721). With no
        // path selected, a new Work Path replaces the old one. The drawn path ends up selected.
        // A resumed draft whose subpath changed meanwhile joins the path it came from, as a new
        // subpath, even with nothing selected in the Paths panel.
        let target = draft_target(app, pen);
        let name = target.clone().unwrap_or_else(|| "work".into());
        into_work_path = name == "work";
        let mut params = json!({"name": name, "path": path, "historyName": freeform.then_some("Freeform Pen")});
        if target.is_some() {
            params["op"] = json!(op.unwrap_or("combine"));
        }
        let saved = name == "layer";
        if saved {
            params["saved"] = json!(true);
        }
        app.run("path.set", params).inspect(|_| {
            app.ui.selected_path_saved = saved;
            app.ui.selected_path = Some(name);
        })
    };
    if let Err(e) = r {
        app.ui.status = e;
        app.ui.status_error = true;
        return None;
    }
    Some(into_work_path)
}

/// The document path a Path-mode draft joins when committed (not into a vector mask): the path it
/// resumed, else the path selected in the Paths panel. `None`: it becomes a new Work Path.
fn draft_target(app: &PhotocraftApp, pen: &PenPath) -> Option<String> {
    let exists = |n: &String| app.session.active().is_some_and(|st| path_exists(&st.doc, n));
    let resumed_from =
        pen.resumes.as_ref().filter(|r| r.layer.is_none() && app.session.active().is_some_and(|st| st.doc.id.0 == r.doc)).map(|r| r.path.clone());
    resumed_from.filter(exists).or_else(|| app.ui.selected_path.clone().filter(exists))
}

/// What Make Shape turns a Path-mode draft into, without committing it: the path the commit would
/// leave (the draft joined to the path it goes into, with the Path Operation, or alone as a new
/// Work Path), and whether that is the Work Path, which the shape then takes. With a vector mask
/// targeted, the draft alone: the mask stays as it was. `None` with no document.
pub(super) fn draft_shape_path(app: &PhotocraftApp, pen: &PenPath) -> Option<(Value, bool)> {
    let drawn = path_json(&pen_path(pen));
    let doc = &app.session.active()?.doc;
    if pen.resumes.as_ref().is_some_and(|r| r.layer.is_some()) || targeted_vector_mask(app).is_some() {
        return Some((drawn, false));
    }
    if let Some(r) = pen.resumes.as_ref().filter(|r| r.doc == doc.id.0)
        && let Some(p) = with_resumed_subpath(doc, r, &drawn)
    {
        return Some((p, r.path == "work"));
    }
    // With nothing to join, the commit's new Work Path would replace the old one.
    let Some(name) = draft_target(app, pen) else { return Some((drawn, true)) };
    let existing = doc_path(doc, &name)?;
    let mut p = path_json(existing);
    let op = pen_path_op(&app.ui.tool_options).unwrap_or("combine");
    if let (Some(subs), Some(new)) = (p.get_mut("subpaths").and_then(Value::as_array_mut), drawn.get("subpaths").and_then(Value::as_array)) {
        subs.extend(new.iter().cloned().map(|mut sp| {
            sp["op"] = json!(op);
            sp
        }));
    }
    Some((p, name == "work"))
}

/// Does `doc` have the path the Paths panel calls `name`: "work", or a saved path's name?
pub(super) fn path_exists(doc: &Document, name: &str) -> bool {
    doc_path(doc, name).is_some()
}

/// Does the path of `doc` called `name` have `pen`'s draft as one of its subpaths?
pub(super) fn path_holds(doc: &Document, name: &str, pen: &PenPath) -> bool {
    let drawn = pen_path(pen);
    let Some((path, drawn)) = doc_path(doc, name).zip(drawn.subpaths.first()) else { return false };
    path.subpaths.iter().any(|sub| same_subpath(sub, drawn))
}

/// The path the Paths panel calls `name`: "work", or a saved path's name.
fn doc_path<'a>(doc: &'a Document, name: &str) -> Option<&'a Path> {
    if name == "work" { doc.work_path.as_ref() } else { doc.paths.iter().find(|p| p.name == name).map(|p| &p.path) }
}

/// The path a Pen path carries on (#6593): a targeted vector mask, else in Shape mode the
/// selected shape layer's, else the path a new Pen path would join (the one selected in the Paths
/// panel, else the work path). Its Paths-panel name ("layer" for a layer's), layer and path.
fn resume_target(app: &PhotocraftApp) -> Option<(String, Option<u64>, &Path)> {
    let st = app.session.active()?;
    if let Some(id) = targeted_vector_mask_id(app) {
        let mask = st.doc.layer(photocraft_doc::LayerId(id))?.vector_mask.as_ref()?;
        return Some(("layer".to_string(), Some(id), &mask.path));
    }
    if app.ui.tool_options.vector_mode == VectorMode::Shape {
        let l = st.active_layer.and_then(|id| st.doc.layer(id))?;
        let LayerContent::Shape(sh) = &l.content else { return None };
        return Some(("layer".to_string(), Some(l.id.0), &sh.path));
    }
    let name = app.ui.selected_path.clone().filter(|n| path_exists(&st.doc, n)).unwrap_or_else(|| "work".into());
    // A Work Path hidden by Make Selection isn't carried on: a new path replaces it (#6079).
    if name == "work" && !work_path_shown(app) {
        return None;
    }
    let p = doc_path(&st.doc, &name)?;
    Some((name, None, p))
}

/// The path list's entry for the path [`resume_target`] names.
fn target_ref(app: &PhotocraftApp, name: &str, layer: Option<u64>) -> Option<crate::direct_select::PathRef> {
    let st = app.session.active()?;
    Some(match layer {
        Some(id) => crate::direct_select::PathRef::Layer(id),
        None if name == "work" => crate::direct_select::PathRef::Work,
        None => crate::direct_select::PathRef::Saved(st.doc.paths.iter().position(|p| p.name == name)?),
    })
}

/// Subpath `index` of the path a Pen path carries on, as a Pen path to carry on drawing from its
/// last anchor, or from its first when `reversed`: then its knots run backwards, handles swapped.
/// The carried knots are the draft's `kept` run.
fn resumed(doc: u64, name: String, layer: Option<u64>, index: usize, sub: &photocraft_doc::vector::Subpath, reversed: bool) -> PenPath {
    let mut knots: Vec<Knot> = sub.knots.iter().map(edit_knot).collect();
    if reversed {
        knots.reverse();
        for k in &mut knots {
            std::mem::swap(&mut k.in_ctrl, &mut k.out_ctrl);
        }
    }
    let resumes = Resumed { doc, path: name, layer, index, was: sub.clone(), turn_back: false };
    PenPath { kept: knots.len(), draft: EditSubpath::new(knots, false), resumes: Some(resumes), ..Default::default() }
}

/// The open ends of the path a press would carry on, for `PenTool::ends`: the path's key, the end's knot and its point.
/// The last knot comes first, as it wins a tie.
pub(super) fn ends(app: &PhotocraftApp) -> Vec<(u64, KnotRef, Point)> {
    let Some((name, layer, path)) = resume_target(app) else { return Vec::new() };
    let Some(key) = target_ref(app, &name, layer).map(|r| r.key()) else { return Vec::new() };
    let mut ends = Vec::new();
    for (i, sub) in path.subpaths.iter().enumerate().filter(|(_, s)| !s.closed) {
        let at = |k: usize| sub.knots.get(k).map(|knot| (key, KnotRef::new(i, k), Point::new(knot.anchor.x, knot.anchor.y)));
        let n = sub.knots.len();
        ends.extend(n.checked_sub(1).and_then(at));
        if n > 1 {
            ends.extend(at(0));
        }
    }
    // Of ends on one point the pen carries on the first: the one Direct Selection has selected (#10726), else the last
    // knot of the earlier subpath.
    if let Some((target, subpath, knot)) = crate::direct_select::selected_open_end(app)
        && target_ref(app, &name, layer) == Some(target)
    {
        ends.sort_by_key(|(_, at, _)| (at.subpath, at.knot) != (subpath, knot));
    }
    ends
}

/// The open end Direct Selection has selected, for `PenTool::carry_on`: with it selected the Curvature Pen's next press
/// carries that subpath on from there (#10726). `None` unless the end is in the path a Pen path carries on
/// ([`resume_target`]): one in another path starts a new one.
pub(super) fn carry_on(app: &PhotocraftApp) -> Option<(u64, KnotRef, EditSubpath)> {
    let (target, subpath, knot) = crate::direct_select::selected_open_end(app)?;
    let (name, layer, _) = resume_target(app)?;
    let at = target_ref(app, &name, layer).filter(|r| *r == target)?;
    let resumed = resume_end(app, subpath, knot)?;
    Some((at.key(), KnotRef::new(subpath, knot), resumed.draft))
}

/// The open subpath `subpath` of the path a Pen path carries on ([`resume_target`]), as a Pen path to carry on drawing
/// from its end `knot`: the first or last anchor (#6593). `None` for another knot, or a closed subpath.
fn resume_end(app: &PhotocraftApp, subpath: usize, knot: usize) -> Option<PenPath> {
    let (name, layer, path) = resume_target(app)?;
    let sub = path.subpaths.get(subpath).filter(|s| !s.closed)?;
    let reversed = if knot + 1 == sub.knots.len() {
        false
    } else if knot == 0 {
        true
    } else {
        return None;
    };
    Some(resumed(app.session.active()?.doc.id.0, name, layer, subpath, sub, reversed))
}

/// What `PenEvent::Resumed(key, knot)` makes the draft: the end `knot` of the path `key`, which must still be the path
/// a Pen path carries on.
pub(super) fn resume_key(app: &PhotocraftApp, key: u64, knot: KnotRef) -> Option<PenPath> {
    let (name, layer, _) = resume_target(app)?;
    if target_ref(app, &name, layer)?.key() != key {
        return None;
    }
    resume_end(app, knot.subpath, knot.knot)
}

/// The resumed path with its subpath carried on: the one subpath of `drawn` takes the old one's
/// anchors and closing, which keeps its other settings (its path operation). The anchors go in
/// backwards when `r.turn_back` says so. `None` when the subpath is no longer the one drawing
/// resumed (another document, or the path changed).
fn with_resumed_subpath(doc: &Document, r: &Resumed, drawn: &Value) -> Option<Value> {
    let path = resumed_path(doc, r)?;
    if path.subpaths.get(r.index) != Some(&r.was) {
        return None;
    }
    let mut p = path_json(path);
    let slot = p.get_mut("subpaths")?.as_array_mut()?.get_mut(r.index)?.as_object_mut()?;
    let new = drawn.get("subpaths")?.get(0)?;
    let mut knots = new.get("knots")?.as_array()?.clone();
    if r.turn_back {
        knots.reverse();
        for k in knots.iter_mut().filter_map(Value::as_object_mut) {
            if let (Some(before), Some(after)) = (k.remove("in"), k.remove("out")) {
                k.insert("in".into(), after);
                k.insert("out".into(), before);
            }
        }
    }
    slot.insert("closed".into(), new.get("closed")?.clone());
    slot.insert("knots".into(), Value::Array(knots));
    Some(p)
}

/// The path a resumed subpath belongs to, while `doc` is the document drawing resumed in: a shape
/// layer's or a vector mask's, or a document path.
fn resumed_path<'a>(doc: &'a Document, r: &Resumed) -> Option<&'a Path> {
    if doc.id.0 != r.doc {
        return None;
    }
    let Some(id) = r.layer else { return doc_path(doc, &r.path) };
    let l = doc.layer(photocraft_doc::LayerId(id))?;
    match &l.content {
        LayerContent::Shape(sh) => Some(&sh.path),
        _ => l.vector_mask.as_ref().map(|m| &m.path),
    }
}

/// Commit a resumed Pen path (#6593) into a shape layer or vector mask: the carried-on subpath
/// takes its old place, one step. Closing the open path a shape layer was made of gives it the
/// options bar's fill and stroke, as drawing it closed would have. `None` when the draft resumes
/// a document path, or its subpath changed meanwhile.
fn commit_resumed_on_layer(app: &mut PhotocraftApp, pen: &PenPath, path: &Value, closed: bool, freeform: bool) -> Option<Result<Value, String>> {
    let r = pen.resumes.as_ref()?;
    let id = r.layer?;
    let st = app.session.active()?;
    let Some(p) = with_resumed_subpath(&st.doc, r, path) else {
        // A live draft never makes a second layer: its layer's subpath changed under it.
        return pen.live_layer.then(|| Err("Pen draft target is stale; no path was changed".to_string()));
    };
    let layer = st.doc.layer(photocraft_doc::LayerId(id))?;
    // Finishing a live draft open leaves its layer as it is: no step when the anchors are in it (#12909), nor when a
    // save put them there (#33131).
    if (pen.live_layer || pen.saved) && !closed && in_document(app, pen) {
        return Some(Ok(Value::Null));
    }
    let LayerContent::Shape(sh) = &layer.content else {
        return Some(app.run("layer.vectorMask.edit", json!({"layer": id, "path": p})));
    };
    let mut params = json!({"layer": id, "path": p});
    // Closing a shape made of open paths gives it the options bar's fill and stroke, as drawing it closed would have.
    // A Pen shape has its fill from the first anchor (#12909), so besides one with no fill this counts one whose fill
    // is still the options bar's; a fill set by hand stays.
    let pen_paint = sh.fill.is_none() || (app.ui.tool_options.shape_fill && sh.fill.as_ref() == Some(&super::shapes::tool_paint(app, false)));
    if closed && (pen.live_layer || (pen_paint && sh.path.subpaths.iter().all(|s| !s.closed))) {
        params["fill"] = fill_param(app);
        params["stroke"] = stroke_param(app);
    }
    if pen.curvature && pen.live_layer && closed {
        params["stepName"] = json!("Close Path");
    }
    if freeform {
        // The stroke's own step (#33954). The layer keeps its Align Edges: the option is the next new shape's.
        params["stepName"] = json!("Freeform Pen");
    } else if app.ui.tool_options.vector_mode == craft::draw::ui::shape::VectorMode::Shape {
        params["useAlignedRendering"] = json!(app.ui.tool_options.align_edges);
    }
    Some(app.run("shape.edit", params))
}

// ---------------------------------------------------------------------------------------------
// The live shape layer (#12909, #12752): in Shape mode with New Layer the Pen's or Curvature Pen's first anchor makes the shape layer, and the
// layer takes each anchor as it is placed, so its fill shows while the path is still open.

/// Is `pen` a fresh draft that makes its shape layer now: one anchor, drawn with the Pen or the Curvature Pen, in Shape
/// mode with New Layer, not carrying a path on?
fn starts_live_shape(app: &PhotocraftApp, pen: &PenPath) -> bool {
    pen.draft.knots.len() == 1
        && pen.resumes.is_none()
        && !pen.live_layer
        && !pen.commit_failed
        && pen.drawn_with(app.ui.tool)
        && app.ui.tool_options.vector_mode == VectorMode::Shape
        && pen_path_op(&app.ui.tool_options).is_none()
}

/// Run `id` on the live draft's layer with the draft set aside: after every command `PhotocraftApp::run` reconciles
/// the Pen draft with the document (`sync_views`), and would cancel one whose document just changed as stale. The
/// draft comes back as it was; callers rebind it. The anchors picked on the draft stay picked across the write: it is
/// the live path's own, not an edit of the document that ends their selection.
fn run_beside_draft(app: &mut PhotocraftApp, id: &str, params: Value) -> Result<Value, String> {
    beside_draft(app, |app| app.run(id, params))
}

/// Run `f`, which writes the draft into the document, with the draft set aside ([`run_beside_draft`]).
fn beside_draft<R>(app: &mut PhotocraftApp, f: impl FnOnce(&mut PhotocraftApp) -> R) -> R {
    let pen = app.ui.pen.take();
    let ds = &app.ui.direct_selection;
    let picked = (ds.target == Some(crate::direct_select::PathRef::Pen) && crate::direct_select::still_valid(app, ds))
        .then(|| std::mem::take(&mut app.ui.direct_selection));
    let r = f(app);
    app.ui.pen = pen;
    if let Some(picked) = picked {
        crate::direct_select::keep_after_command(app, picked);
    }
    r
}

/// The draft's first anchor makes its shape layer, with the options bar's fill and the open path's stroke. The draft
/// then carries that layer's subpath (`resumes`, `live_layer`). A refused layer leaves the draft as before: the shape
/// is made when the path is finished.
pub(super) fn start_live_shape(app: &mut PhotocraftApp) {
    let Some(pen) = app.ui.pen.as_ref().filter(|p| starts_live_shape(app, p)) else { return };
    let params = json!({"kind": "path", "path": path_json(&pen_path(pen)), "fill": fill_param(app), "stroke": super::shapes::open_pen_stroke_param(app),
        "useAlignedRendering": app.ui.tool_options.align_edges});
    let made = match run_beside_draft(app, "shape.create", params) {
        Ok(made) => made,
        Err(e) => {
            app.ui.status = e;
            app.ui.status_error = true;
            return;
        }
    };
    let Some(mut pen) = app.ui.pen.take() else { return };
    let made = made.get("layer").and_then(Value::as_u64).and_then(|id| {
        let st = app.session.active()?;
        let LayerContent::Shape(sh) = &st.doc.layer(photocraft_doc::LayerId(id))?.content else { return None };
        Some((st.doc.id.0, id, sh.path.subpaths.first()?.clone()))
    });
    if let Some((doc, id, was)) = made {
        pen.resumes = Some(Resumed { doc, path: "layer".into(), layer: Some(id), index: 0, was, turn_back: false });
        pen.live_layer = true;
        pen.kept = 0;
    }
    super::pen_resume::rebind_owner(app, &mut pen);
    if let (Some(owner), Some(id)) = (pen.owner.as_mut(), pen.resumes.as_ref().and_then(|r| r.layer)) {
        // Finishing the path leaves the new layer active, not the one drawing began above.
        owner.layer = Some(photocraft_doc::LayerId(id));
    }
    app.ui.pen = Some(pen);
}

/// Align Edges changed while a path is drawn: a live draft's layer takes it at once, as finishing the path open writes
/// nothing more. `false` when the document refused it, with the reason in the status bar.
pub(super) fn set_live_align_edges(app: &mut PhotocraftApp, value: bool) -> bool {
    let Some(id) = app.ui.pen.as_ref().filter(|p| p.live_layer).and_then(|p| p.resumes.as_ref()?.layer) else { return true };
    match run_beside_draft(app, "shape.edit", json!({"layer": id, "useAlignedRendering": value})) {
        Ok(_) => {
            follow_live_layer(app);
            true
        }
        Err(e) => {
            app.ui.status = e;
            app.ui.status_error = true;
            false
        }
    }
}

/// Do two subpaths have the same anchors and closing?
fn same_subpath(a: &photocraft_doc::vector::Subpath, b: &photocraft_doc::vector::Subpath) -> bool {
    a.closed == b.closed && a.knots == b.knots
}

/// The subpath of its layer a live draft carries, in `doc`.
fn live_subpath<'a>(doc: &'a Document, pen: &PenPath) -> Option<&'a photocraft_doc::vector::Subpath> {
    let r = pen.resumes.as_ref()?;
    resumed_path(doc, r)?.subpaths.get(r.index)
}

/// Does the path `pen` carries on have exactly the draft's anchors and closing?
pub(super) fn in_document(app: &PhotocraftApp, pen: &PenPath) -> bool {
    let sub = app.session.active().and_then(|st| live_subpath(&st.doc, pen));
    sub.zip(pen_path(pen).subpaths.first()).is_some_and(|(a, b)| same_subpath(a, b))
}

/// Would [`save_draft`] write `pen`'s draft into the active document? Its owner is that document and still valid, it has
/// enough anchors (two, or one when it carries on a path a save wrote) and the document does not have them yet.
fn commits_draft(app: &PhotocraftApp, pen: &PenPath) -> bool {
    let here = pen.owner.as_ref().is_some_and(|o| o.valid(app));
    let too_short = pen.draft.knots.len() < if pen.saved { 1 } else { 2 };
    here && !too_short && !in_document(app, pen)
}

/// Does the active document lack the drawing the Pen has open, which a save would write (#33131)? Such a drawing does
/// not mark the document as changed, so Save must stay available for it.
pub(crate) fn draft_unsaved(app: &PhotocraftApp) -> bool {
    app.ui.pen.as_ref().is_some_and(|pen| commits_draft(app, pen))
}

/// Before a save: the path being drawn goes into the document as finishing it would put it there, one History step, so
/// the file has it, and the Pen carries on drawing it from there (#33131). A live draft whose anchors are in the
/// document already is skipped like any draft that is; one with anchors the document has not taken (a refused or unnamed
/// edit) goes in like any other, and its refusal stops the save. One anchor is no path yet, and a refused draft whose
/// document moved on waits for the user as before. When the document refuses the path the draft stays as it was and
/// the save must not go ahead without it: the refusal is returned.
pub(crate) fn save_draft(app: &mut PhotocraftApp) -> Result<(), String> {
    // A deferred save (Save As) refocuses its own document while another tab's draft is open: that drawing is not the
    // save's to commit or cancel.
    let elsewhere = app.ui.pen.as_ref().and_then(|p| p.owner.as_ref()).is_some_and(|o| app.session.active().is_none_or(|st| st.doc.id != o.document));
    if elsewhere {
        return Ok(());
    }
    cancel_stale_pen(app);
    let Some(pen) = app.ui.pen.clone() else { return Ok(()) };
    if !commits_draft(app, &pen) {
        return Ok(());
    }
    let before = super::pen_resume::current_doc(app);
    let steps = app.session.active().map(|st| st.history.past_len());
    beside_draft(app, |app| commit_path_named(app, &pen, pen.draft.closed, pen.freeform_origin))?;
    let stepped = app.session.active().map(|st| st.history.past_len()) != steps;
    super::pen_resume::remember_finish(app, super::pen_resume::draft_before_finish(&pen), &before);
    let ended = pen.freeform_origin || (pen.commit_failed && pen.draft.closed);
    let place = if ended { None } else { written_at(app, &pen) };
    let Some(place) = place else {
        // Nothing to carry on from: the path stays finished.
        super::host::drop_draft(app);
        return Ok(());
    };
    let layer = place.layer;
    let mut pen = PenPath { resumes: Some(place), saved: true, commit_failed: false, ..pen };
    super::pen_resume::rebind_owner(app, &mut pen);
    if let (Some(owner), Some(id)) = (pen.owner.as_mut(), layer) {
        // Finishing the path leaves the layer that has it active, not the one drawing began above.
        owner.layer = Some(photocraft_doc::LayerId(id));
    }
    app.ui.pen = Some(pen);
    if stepped && app.ui.pen.as_ref().is_some_and(|p| p.live_path) {
        // The save's step is the live Work Path's own work too: Redo back to it must not read as another command's.
        record_live_step(app);
    }
    Ok(())
}

/// Will [`save_draft`] add a shape layer to the document?
pub(crate) fn draft_adds_layer(app: &PhotocraftApp) -> bool {
    app.ui.pen.as_ref().is_some_and(|p| {
        p.resumes.is_none() && p.draft.knots.len() >= 2 && p.owner.as_ref().is_some_and(|o| o.valid(app) && matches!(o.target, super::PenTarget::Shape { .. }))
    })
}

/// Where the commit that just ran put `pen`'s draft: the last subpath with its anchors in the path it went into.
fn written_at(app: &PhotocraftApp, pen: &PenPath) -> Option<Resumed> {
    let st = app.session.active()?;
    let (path, layer) = match &pen.owner.as_ref()?.target {
        super::PenTarget::VectorMask(id) => ("layer".to_string(), Some(*id)),
        super::PenTarget::Shape { .. } => ("layer".to_string(), Some(st.active_layer?.0)),
        super::PenTarget::Path { .. } => (app.ui.selected_path.clone()?, None),
    };
    let drawn = pen_path(pen);
    let mut place = Resumed { doc: st.doc.id.0, path, layer, index: 0, was: drawn.subpaths.first()?.clone(), turn_back: false };
    let subpaths = &resumed_path(&st.doc, &place)?.subpaths;
    // A commit that carried a subpath on wrote it where it was; one that added a subpath wrote the last one.
    let carried = pen.resumes.as_ref().filter(|r| r.doc == place.doc && r.path == place.path && r.layer == place.layer).map(|r| r.index);
    place.index = carried
        .filter(|&i| subpaths.get(i).is_some_and(|s| same_subpath(s, &place.was)))
        .or_else(|| subpaths.iter().rposition(|s| same_subpath(s, &place.was)))?;
    place.was = subpaths.get(place.index)?.clone();
    Some(place)
}

/// The live draft has taken in the document the last command made: the subpath it carries and its owner are that
/// state's.
fn follow_live_layer(app: &mut PhotocraftApp) {
    let Some(mut pen) = app.ui.pen.take() else { return };
    let was = app.session.active().and_then(|st| live_subpath(&st.doc, &pen).cloned());
    if let (Some(r), Some(was)) = (pen.resumes.as_mut(), was) {
        r.was = was;
    }
    super::pen_resume::rebind_owner(app, &mut pen);
    // The checkbox and a closing write take Align Edges from the draft: keep what Undo, Redo or Properties left on the layer.
    let layer = pen.resumes.as_ref().filter(|_| pen.live_layer).and_then(|r| r.layer);
    if let Some(layer) = layer.and_then(|id| app.session.active()?.doc.layer(photocraft_doc::LayerId(id)))
        && let LayerContent::Shape(sh) = &layer.content
        && let Some(owner) = pen.owner.as_mut()
    {
        owner.options.align_edges = sh.use_aligned_rendering;
    }
    app.ui.pen = Some(pen);
}

/// The live draft's anchors go into its shape layer, one History step, when they differ: after a press ends or a key
/// changes the draft (`host::drain`). A refused edit is reported; the anchors stay in the draft for the next anchor or
/// the finish to try again.
pub(super) fn sync_live_layer_from_draft(app: &mut PhotocraftApp) {
    let Some(pen) = app.ui.pen.as_ref().filter(|p| p.live_layer && !p.commit_failed && !p.draft.knots.is_empty()) else { return };
    let Some((r, id)) = pen.resumes.as_ref().and_then(|r| Some((r, r.layer?))) else { return };
    let drawn = pen_path(pen);
    let Some(st) = app.session.active() else { return };
    let both = live_subpath(&st.doc, pen).zip(drawn.subpaths.first());
    if !pen.pressed_anchor && both.is_some_and(|(a, b)| same_subpath(a, b)) {
        return;
    }
    // The Pen's steps keep the command's own name; the Curvature Pen's are measured (#12752).
    let label = both.filter(|_| pen.curvature).and_then(|(path, drawing)| curvature_step_name(pen, path, drawing));
    let Some(path) = with_resumed_subpath(&st.doc, r, &path_json(&drawn)) else { return };
    match run_beside_draft(app, "shape.edit", json!({"layer": id, "path": path, "stepName": label})) {
        Ok(_) => follow_live_layer(app),
        Err(e) => {
            app.ui.status = e;
            app.ui.status_error = true;
        }
    }
}

/// Does the live draft have anchors its document path has not taken (a refused edit), while that path is still as the
/// draft last left it? Undo then takes those back one by one, as anchors of the draft alone (`host::remove_last`).
pub(super) fn live_anchors_pending(app: &PhotocraftApp) -> bool {
    let (Some(pen), Some(st)) = (app.ui.pen.as_ref().filter(|p| p.live_layer || p.live_path), app.session.active()) else { return false };
    let drawn = pen_path(pen);
    live_subpath(&st.doc, pen)
        .is_some_and(|sub| pen.resumes.as_ref().is_some_and(|r| *sub == r.was) && !drawn.subpaths.first().is_some_and(|d| same_subpath(sub, d)))
}

/// Edit › Undo while a live shape layer or Work Path is being drawn, with no anchor pending: undo its last History
/// step, which is its last anchor (or the layer or Work Path itself with the first); the draft follows the document.
pub(super) fn undo_live_step(app: &mut PhotocraftApp) -> bool {
    if let Err(e) = run_beside_draft(app, "edit.undo", json!({})) {
        app.ui.status = e;
        app.ui.status_error = true;
        return true;
    }
    rebuild_live_draft(app);
    true
}

/// A live draft whose document moved on (Undo, Redo, the History panel…) follows its layer or path: the draft is rebuilt
/// from the layer's or path's open subpath, or dropped when it is gone, closed or empty. When that subpath is as the
/// draft last left it (an edit elsewhere in the document), the draft keeps its anchors, including any it refused, and
/// only follows the new document state. Returns the rebuilt draft, which the Pen must draw from now on.
pub(super) fn sync_live_draft_from_layer(app: &mut PhotocraftApp) -> Option<EditSubpath> {
    let pen = app.ui.pen.as_ref().filter(|p| (p.live_layer || p.live_path) && !p.commit_failed)?;
    let (owner, r) = (pen.owner.as_ref()?, pen.resumes.as_ref()?);
    let st = app.session.active()?;
    if st.doc.id != owner.document || owner.valid(app) {
        return None;
    }
    if live_subpath(&st.doc, pen).is_some_and(|sub| !sub.closed && *sub == r.was) {
        follow_live_layer(app);
        return None;
    }
    if pen.live_layer {
        return rebuild_live_draft(app);
    }
    // A live Work Path draft follows its path when the document moved to a state the Pen's own clicks made: back to an
    // earlier one (Undo, Step Backward, the History panel: a state is waiting to be redone) or forward to one of its
    // clicks (Redo, Step Forward, the History panel at the tip). What names them is not the step's label: `path.set`
    // takes a Pen step name from ANY caller (`crates/engine-core/src/cmd/vector_cmds/paths.rs:86-97` only checks it
    // against the list), so a control-channel, scripted or panel write can put the Work Path under "New Anchor Point"
    // and the label would claim the Pen made it. The proof is the History state itself - the draft records the id of
    // every state its own live writes minted (`PenPath::live_steps`, the same id `pen_resume` pins a finish by), and
    // History mints and never reuses those ids, so no parameter can name one. A command from elsewhere left a newer
    // state instead: like any other draft that carried a path on (#6593) it is stale, and `cancel_stale_pen` drops it
    // with the reason rather than quietly going on with the newer path's anchors.
    let pen_stepped_its_own_path = app.session.active().is_some_and(|st| {
        let h = &st.history;
        h.can_redo() || h.row_id(h.past_len()).is_some_and(|id| pen.live_steps.contains(&id))
    });
    if pen_stepped_its_own_path { rebuild_live_draft(app) } else { None }
}

/// Rebuilds a live draft from its layer's or path's open subpath and hands it to the Pen, or drops it when the subpath
/// is gone, closed or empty.
fn rebuild_live_draft(app: &mut PhotocraftApp) -> Option<EditSubpath> {
    if before_the_carry_on(app) {
        drop_carried_draft(app);
        return None;
    }
    let pen = app.ui.pen.as_ref().filter(|p| p.live_layer || p.live_path)?;
    let (curvature, carried) = (pen.curvature, pen.carried.clone());
    let (owner, r, live_layer, live_path, kept, live_steps) =
        (pen.owner.clone(), pen.resumes.clone()?, pen.live_layer, pen.live_path, pen.kept, pen.live_steps.clone());
    let rebuilt = app.session.active().and_then(|st| {
        let sub = resumed_path(&st.doc, &r)?.subpaths.get(r.index).filter(|s| !s.closed && !s.knots.is_empty())?;
        let mut draft = resumed(r.doc, r.path.clone(), r.layer, r.index, sub, false);
        draft.live_layer = live_layer;
        draft.live_path = live_path;
        draft.curvature = curvature;
        draft.carried = carried;
        // The states the Pen's own clicks minted belong to the rebuilt draft too: Redo to the tip and the step after
        // it have to stay recognizable as the Pen's own work (#16686 review).
        draft.live_steps = live_steps;
        // A live shape layer's draft owns every anchor of its layer (#12909); a live Work Path draft keeps which of its
        // anchors the path it picked up brought, so Undo of the pick-up itself still knows it (#12890).
        if live_layer {
            draft.kept = 0;
        } else {
            draft.kept = kept;
        }
        draft.owner = owner;
        Some(draft)
    });
    let Some(draft) = rebuilt else {
        super::host::drop_draft(app);
        return None;
    };
    let path = draft.draft.clone();
    app.ui.pen = Some(draft);
    follow_live_layer(app);
    // As the document has it: solving a Curvature Pen draft again would undo what a ⌘/Ctrl-drag left (#12757).
    super::host::replace_draft_as_moved(app, &path);
    Some(path)
}

/// Is the document back before the first step of a path the Curvature Pen carried on? Unlike the Pen, whose press on
/// the endpoint is the step "Pick-up Path", its first step is the first new anchor, so nothing is being drawn there.
pub(super) fn before_the_carry_on(app: &PhotocraftApp) -> bool {
    let (Some(pen), Some(st)) = (app.ui.pen.as_ref(), app.session.active()) else { return false };
    let h = &st.history;
    pen.carried.is_some() && !(0..=h.past_len()).any(|row| h.row_id(row).is_some_and(|id| pen.live_steps.contains(&id)))
}

/// Drops the draft of a carried-on path and selects the endpoint it was carried on from, as before its first anchor:
/// the next click carries the path on again. Further back in History the path is another one, and nothing is selected.
fn drop_carried_draft(app: &mut PhotocraftApp) {
    let end = app.ui.pen.as_ref().and_then(|pen| {
        let (knot, was) = pen.carried.as_ref()?;
        live_subpath(&app.session.active()?.doc, pen).filter(|sub| *sub == was)?;
        Some([pen.resumes.as_ref()?.index, *knot])
    });
    super::host::drop_draft(app);
    if let Some(end) = end {
        app.ui.direct_selection = crate::direct_select::DirectSelection {
            target: Some(crate::direct_select::PathRef::Work),
            anchors: vec![end],
            owner: crate::direct_select::Owner::current(app),
            ..Default::default()
        };
    }
}

// ---------------------------------------------------------------------------------------------
// The live Work Path (#12890, #12752): in Path mode the Pen's or Curvature Pen's first anchor makes the Work Path, and the path takes every
// further click as a History step of its own, so one Undo takes back one click. The step names are the reference
// application's (its measured rows); the draft keeps carrying that path's subpath, as a live shape layer's does.

/// Is `pen` a fresh Pen draft that draws straight into the Work Path: one anchor, drawn with the Pen or the
/// Curvature Pen in Path mode with a Path Operation that joins, nothing carried on, no vector mask targeted, and the Work Path
/// as the destination its finish would pick? A selected saved path and the other operations were not measured and keep
/// today's draft-until-the-finish route. Which operations join this way follows #12890's measured configuration, the Pen
/// in Path mode after Reset Tool: Combine while that was the default (#7648) and Exclude now that the default is
/// Exclude Overlapping Shapes (#12905).
fn starts_live_path(app: &PhotocraftApp, pen: &PenPath) -> bool {
    pen.draft.knots.len() == 1
        && pen.resumes.is_none()
        && !pen.live_layer
        && !pen.live_path
        && !pen.commit_failed
        && pen.drawn_with(app.ui.tool)
        && app.ui.tool_options.vector_mode == VectorMode::Path
        && matches!(pen_path_op(&app.ui.tool_options), Some("combine" | "exclude"))
        && targeted_vector_mask(app).is_none()
        && draft_target(app, pen).as_deref().is_none_or(|n| n == "work")
}

/// The live write of this draft just made a History state: record the id History minted for it
/// (`History::row_id` of the current row), which is what `sync_live_draft_from_layer` accepts as the Pen's own
/// click. History mints these ids and never reuses them, and no command parameter names one, so a `path.set` from
/// the control channel or a script cannot leave this mark even when it carries a Pen step name (#16686 review).
fn record_live_step(app: &mut PhotocraftApp) {
    let (Some(st), Some(pen)) = (app.session.active(), app.ui.pen.as_mut()) else { return };
    if let Some(id) = st.history.row_id(st.history.past_len()) {
        pen.live_steps.push(id);
    }
}

/// The first anchor makes the Work Path with that one anchor in it; the draft then carries the path's new subpath
/// (`resumes`, `live_path`), so each further click is a step of its own. With the Work Path selected in the Paths panel
/// the click joins it, which the reference names "New Path Component"; with nothing selected it replaces it: "New Work
/// Path". A refused write leaves the draft as it was: the anchors go in at the next click or at the finish.
pub(super) fn start_live_path(app: &mut PhotocraftApp) {
    let Some(pen) = app.ui.pen.as_ref().filter(|p| starts_live_path(app, p)) else { return };
    let append = draft_target(app, pen).is_some();
    // The subpath the write puts in place: joining a path adds it at the end of what is there, so the count the path
    // had is its index. A replacing write leaves the drawn path the document's only one (`paths.rs`: `path.set` without
    // `op`), however many subpaths the replaced path had, so its subpath is the one at index zero.
    let index = if append { app.session.active().map_or(0, |st| st.doc.work_path.as_ref().map_or(0, |p| p.subpaths.len())) } else { 0 };
    let mut params = json!({"name": "work", "path": path_json(&pen_path(pen)), "historyName": if append { "New Path Component" } else { "New Work Path" }});
    if append {
        params["op"] = json!(pen_path_op(&app.ui.tool_options).unwrap_or("combine"));
    }
    if let Err(e) = run_beside_draft(app, "path.set", params) {
        app.ui.status = e;
        app.ui.status_error = true;
        return;
    }
    record_live_step(app);
    let Some(mut pen) = app.ui.pen.take() else { return };
    let made: Option<(u64, photocraft_doc::vector::Subpath)> =
        app.session.active().and_then(|st| Some((st.doc.id.0, st.doc.work_path.as_ref()?.subpaths.get(index)?.clone())));
    if let Some((doc, was)) = made {
        pen.resumes = Some(Resumed { doc, path: "work".into(), layer: None, index, was, turn_back: false });
        pen.live_path = true;
        pen.kept = 0;
    }
    super::pen_resume::rebind_owner(app, &mut pen);
    app.ui.pen = Some(pen);
}

/// Is `pen` a draft carried on from the end point of an open subpath of the Work Path, drawn live like a fresh one
/// (#12890)? The Pen's press that picked it up is the step "Pick-up Path". The Freeform Pen, a saved path,
/// a vector mask and the remaining Path Operations were not measured and keep today's route (the Path-mode
/// default Combine and now Exclude both join this way, as #12890 measured after Reset Tool, see
/// [`starts_live_path`]). A Work Path that a finish hid
/// (#12892) is not drawn, so nothing can be carried on from it: `resume_target` refuses it the same way, and minting
/// from it here would put a live path back beside a hidden one.
fn carries_on_live_path(app: &PhotocraftApp, pen: &PenPath) -> bool {
    !pen.live_layer
        && !pen.live_path
        && !pen.commit_failed
        && pen.drawn_with(app.ui.tool)
        && app.ui.tool_options.vector_mode == VectorMode::Path
        && matches!(pen_path_op(&app.ui.tool_options), Some("combine" | "exclude"))
        && targeted_vector_mask(app).is_none()
        && work_path_shown(app)
        && pen.resumes.as_ref().is_some_and(|r| r.layer.is_none() && r.path == "work")
}

/// The press on an open Work Path's end point: the path goes on being drawn live from there, and the press is its own
/// step "Pick-up Path". The subpath takes the draft's order, as the finish of a carried-on path always did: picked up
/// at its first anchor, the draft runs it backwards (#6593), and every further click compares with that order. The
/// Curvature Pen carries on with the press that adds the next anchor (#10726), so its pick-up is no step of its own.
pub(super) fn pick_up_live_path(app: &mut PhotocraftApp, knot: usize) {
    if app.ui.pen.as_ref().is_some_and(|p| p.curvature && carries_on_live_path(app, p)) {
        if let Some(pen) = app.ui.pen.as_mut() {
            pen.live_path = true;
            pen.carried = pen.resumes.as_ref().map(|r| (knot, r.was.clone()));
        }
        return;
    }
    let Some(pen) = app.ui.pen.as_ref().filter(|p| carries_on_live_path(app, p)) else { return };
    let Some(r) = pen.resumes.as_ref() else { return };
    let drawn = path_json(&pen_path(pen));
    let (name, full) = (r.path.clone(), app.session.active().and_then(|st| with_resumed_subpath(&st.doc, r, &drawn)));
    let Some(full) = full else { return };
    match run_beside_draft(app, "path.set", json!({"name": name, "path": full, "historyName": "Pick-up Path"})) {
        // Only a write that went through makes the draft live: a refused one keeps today's route, with the anchors in
        // the draft and the finish taking them, and leaves no live path behind (#12890).
        Ok(_) => {
            record_live_step(app);
            if let Some(pen) = app.ui.pen.as_mut() {
                pen.live_path = true;
            }
            follow_live_layer(app);
        }
        Err(e) => {
            app.ui.status = e;
            app.ui.status_error = true;
        }
    }
}

/// The History name of one click's change to the live Work Path (#12890), from what the path holds and what the draft
/// has now: its close, a new anchor at its end, a retracted handle (the press on the last smooth anchor, which the
/// reference names "Pick-up Path"), an anchor the pointer dragged, a handle dragged alone (⌘ on a handle of the path
/// being drawn), an anchor removed (Backspace, or the Pen's click on an anchor) or one inserted between others (its
/// click on a segment). The last three names were not measured in the reference: they follow its "Drag Anchor Point"
/// and the anchor tools' names. Each is a step of its own, so ⌘Z takes back exactly that edit; a change kept in the
/// draft instead left the path and the draft apart, and ⌘Z then took back a click the edit came after.
fn live_step_name(path: &photocraft_doc::vector::Subpath, drawing: &photocraft_doc::vector::Subpath) -> Option<&'static str> {
    if drawing.closed && !path.closed {
        return Some("Close Path");
    }
    if drawing.knots.len() > path.knots.len() && drawing.knots[..path.knots.len()] == path.knots[..] {
        return Some("New Anchor Point");
    }
    if drawing.closed != path.closed {
        return None;
    }
    if drawing.knots.len() + 1 == path.knots.len() {
        return Some("Delete Anchor Point");
    }
    if drawing.knots.len() == path.knots.len() + 1 {
        return Some("Add Anchor Point");
    }
    if drawing.knots.len() != path.knots.len() {
        return None;
    }
    if drawing.knots.iter().zip(&path.knots).any(|(a, b)| a.anchor != b.anchor) {
        return Some("Drag Anchor Point");
    }
    // ⌥-click on the last smooth anchor: its outgoing handle is gone, and that press is "Pick-up Path" too.
    let retracted = |k: &photocraft_doc::Knot| !k.smooth && k.out_ctrl == k.anchor;
    if path.knots.last().is_some_and(|k| !retracted(k)) && drawing.knots.last().is_some_and(retracted) {
        return Some("Pick-up Path");
    }
    (drawing.knots != path.knots).then_some("Drag Direction Point")
}

/// [`live_step_name`] for the Curvature Pen (#12752), as measured. Every new anchor changes the handles of the ones
/// before it, so its edits are told apart by their anchors; the first step of a path carried on from its first anchor
/// turns the subpath round. A press on an anchor is "Drag Anchor Point" even when nothing moved.
fn curvature_step_name(pen: &PenPath, path: &photocraft_doc::vector::Subpath, drawing: &photocraft_doc::vector::Subpath) -> Option<&'static str> {
    if drawing.closed && !path.closed {
        return Some("Close Path");
    }
    let path = facing(path, drawing);
    let (was, now) = (&path.knots, &drawing.knots);
    if now.len() > was.len() && now.iter().zip(was).all(|(a, b)| a.anchor == b.anchor) {
        return Some("New Anchor Point");
    }
    if now.len() < was.len() {
        // Also several selected anchors deleted at once.
        return Some("Delete Anchor Point");
    }
    if now.len() == was.len() {
        if now.iter().zip(was).any(|(a, b)| a.smooth != b.smooth) {
            return Some("Toggle Corner Point");
        }
        if pen.pressed_anchor {
            return Some("Drag Anchor Point");
        }
        if now.iter().zip(was).all(|(a, b)| a.anchor == b.anchor) {
            return (now != was).then_some("Drag Direction Point");
        }
    }
    live_step_name(&path, drawing)
}

/// `path` run the way `drawing` is: a path the Curvature Pen carries on from its first anchor is drawn backwards, and
/// the document has it the other way round until the first step.
fn facing(path: &photocraft_doc::vector::Subpath, drawing: &photocraft_doc::vector::Subpath) -> photocraft_doc::vector::Subpath {
    let mut turned = path.clone();
    turned.knots.reverse();
    for k in &mut turned.knots {
        std::mem::swap(&mut k.in_ctrl, &mut k.out_ctrl);
    }
    let leads = |sub: &photocraft_doc::vector::Subpath| {
        sub.knots.len() <= drawing.knots.len() && sub.knots.iter().zip(&drawing.knots).all(|(a, b)| a.anchor == b.anchor)
    };
    if !leads(path) && leads(&turned) { turned } else { path.clone() }
}

/// The live Work Path takes the draft's anchors as one step, when a click changed them and the change has a measured
/// name (`host::drain`). A refused edit is reported; the anchors stay in the draft for the next click or the finish.
pub(super) fn sync_live_path_from_draft(app: &mut PhotocraftApp) {
    let Some(pen) = app.ui.pen.as_ref().filter(|p| p.live_path && !p.commit_failed && !p.draft.knots.is_empty()) else { return };
    let Some(r) = pen.resumes.as_ref().filter(|r| r.layer.is_none()) else { return };
    let drawn = pen_path(pen);
    let Some(st) = app.session.active() else { return };
    let Some(path) = live_subpath(&st.doc, pen).cloned() else { return };
    let Some(drawing) = drawn.subpaths.first() else { return };
    if !pen.pressed_anchor && same_subpath(&path, drawing) {
        return;
    }
    let name = if pen.curvature { curvature_step_name(pen, &path, drawing) } else { live_step_name(&path, drawing) };
    let Some(label) = name else { return };
    let Some(full) = with_resumed_subpath(&st.doc, r, &path_json(&drawn)) else { return };
    match run_beside_draft(app, "path.set", json!({"name": r.path.clone(), "path": full, "historyName": label})) {
        Ok(_) => {
            record_live_step(app);
            follow_live_layer(app);
        }
        Err(e) => {
            app.ui.status = e;
            app.ui.status_error = true;
        }
    }
}

/// Backspace or Delete on the only anchor of a Work Path the Curvature Pen is drawing live ended the drawing: that
/// anchor leaves the Work Path too, as the step "Delete Anchor Point", so taking every anchor back leaves none in the
/// document, as it did before the anchors went in as they were placed (#12752, #33131). `pen` is the draft before the
/// key. Only a subpath still as the draft last left it is edited; the Pen's own lone anchor stays (#12890).
pub(super) fn remove_live_anchor(app: &mut PhotocraftApp, pen: &PenPath) {
    if !pen.curvature || !pen.live_path || pen.commit_failed || pen.draft.knots.len() != 1 {
        return;
    }
    let Some(r) = pen.resumes.as_ref().filter(|r| r.layer.is_none()) else { return };
    let Some(st) = app.session.active() else { return };
    if pen.owner.as_ref().is_none_or(|o| o.document != st.doc.id) {
        return;
    }
    if !live_subpath(&st.doc, pen).is_some_and(|sub| *sub == r.was && !sub.closed && sub.knots.len() == 1) {
        return;
    }
    if let Err(e) = app.run("path.deleteAnchor", json!({"name": r.path.clone(), "subpath": r.index, "knot": 0})) {
        app.ui.status = e;
        app.ui.status_error = true;
    }
}

/// What the finish of a live Work Path draft still owes the document (#12890): its clicks were steps of their own, so
/// ↩ and Esc add none. `Close` is the closing of a path whose anchors are in it, and `Rest` the anchors a write
/// refused or did not name, which go in under the command's own label.
enum LiveFinish {
    Skip,
    Close,
    Rest,
}

/// [`LiveFinish`] for `pen`'s draft, or `None` while it is not a live Work Path draft. One whose anchors a save put into
/// the document owes nothing either while they are unchanged (#33131).
fn live_finish(app: &PhotocraftApp, pen: &PenPath) -> Option<LiveFinish> {
    if pen.saved && in_document(app, pen) {
        return Some(LiveFinish::Skip);
    }
    if !pen.live_path {
        return None;
    }
    let st = app.session.active()?;
    let path = live_subpath(&st.doc, pen)?;
    let drawing = pen_path(pen).subpaths.first()?.clone();
    if same_subpath(path, &drawing) {
        return Some(LiveFinish::Skip);
    }
    if pen.curvature {
        // Closing solves the whole curve again, and a path carried on without a new anchor yet may only run backwards.
        return Some(match curvature_step_name(pen, path, &drawing) {
            Some("Close Path") => LiveFinish::Close,
            None if facing(path, &drawing).knots == drawing.knots => LiveFinish::Skip,
            _ => LiveFinish::Rest,
        });
    }
    Some(if path.knots == drawing.knots { LiveFinish::Close } else { LiveFinish::Rest })
}

/// The Pen's Path Operations (#1397), in Photoshop's menu order: the `pen_path_op` value, its
/// label and its icon.
pub(crate) const PATH_OPS: [(&str, &str, &str); 5] = [
    ("newLayer", "New Layer", "path-op-new-layer"),
    ("combine", "Combine Shapes", "path-op-combine"),
    ("subtract", "Subtract Front Shape", "path-op-subtract"),
    ("intersect", "Intersect Shape Areas", "path-op-intersect"),
    ("exclude", "Exclude Overlapping Shapes", "path-op-exclude"),
];

/// The operation (`path.set` / `shape.create` `op`) a new Pen path is added with; None for a new
/// shape layer (New Layer, in Shape mode). Path mode has no New Layer: it takes the Path-mode
/// operation ([`pen_path_mode_op`]), which defaults to Exclude Overlapping Shapes (#12905) where
/// this application combined.
pub(crate) fn pen_path_op(o: &ToolOptions) -> Option<&'static str> {
    if o.vector_mode != VectorMode::Shape {
        return Some(pen_path_mode_op(o));
    }
    let op = PATH_OPS.iter().map(|(v, ..)| *v).find(|v| *v == o.pen_path_op).unwrap_or("newLayer");
    (op != "newLayer").then_some(op)
}

/// The Path-mode operation the Pen, the Freeform Pen, the Curvature Pen, Path Selection and Direct
/// Selection share (#12905): the pick made for Path mode, or `pen_path_op` while none has been made
/// yet, which is how a settings file from an older build - it had one value for both modes - keeps
/// the operation it saved. Path mode has no New Layer: an unset value, a saved "newLayer" and an
/// unknown one all read as Exclude Overlapping Shapes, the reference application's default after
/// Reset Tool.
pub(crate) fn pen_path_mode_op(o: &ToolOptions) -> &'static str {
    let saved = o.pen_path_mode_op.as_deref().unwrap_or(&o.pen_path_op);
    match PATH_OPS.iter().map(|(v, ..)| *v).find(|v| *v == saved) {
        Some(op) if op != "newLayer" => op,
        _ => "exclude",
    }
}

/// The operation (`shape.create` `op`) a Shape-tool drag is added with (#13235); None for a new
/// shape layer (New Layer, in Shape mode). Path mode has no New Layer: there it is Exclude
/// Overlapping Shapes, as the reference application's default.
pub(crate) fn shape_path_op(o: &ToolOptions) -> Option<&'static str> {
    let op = PATH_OPS.iter().map(|(v, ..)| *v).find(|v| *v == o.shape_path_op).unwrap_or("newLayer");
    match op {
        "newLayer" if o.shape_mode == VectorMode::Shape => None,
        "newLayer" => Some("exclude"),
        op => Some(op),
    }
}

/// Whether the active tool draws shape layers (so New Layer applies): the Shape tools in Shape
/// mode, the Pens in Shape mode; Path Selection and Direct Selection have no shape layer to make.
pub(super) fn tool_in_shape_mode(app: &PhotocraftApp) -> bool {
    let (tool, o) = (app.ui.tool, &app.ui.tool_options);
    if matches!(tool, Tool::PathSelection | Tool::DirectSelection) {
        false
    } else if super::shapes::is_shape_tool(tool) {
        o.shape_mode == VectorMode::Shape
    } else {
        o.vector_mode == VectorMode::Shape
    }
}

/// The active tool's resolved operation (see `pen_path_op`, `pen_path_mode_op` and `shape_path_op`).
/// Path Selection and Direct Selection make no shape layer, so they read the Path-mode value even
/// while the Pens happen to be in Shape mode (#12905).
pub(super) fn tool_path_op(app: &PhotocraftApp) -> Option<&'static str> {
    let o = &app.ui.tool_options;
    if super::shapes::is_shape_tool(app.ui.tool) {
        shape_path_op(o)
    } else if tool_in_shape_mode(app) {
        pen_path_op(o)
    } else {
        Some(pen_path_mode_op(o))
    }
}

/// Store a Path Operations pick (the options-bar menu, the `+`/`-` keys or the control channel) for
/// the active tool: the Shape tools' own value, the Pens' value for the mode they are in, and for
/// Path Selection and Direct Selection the Path-mode value they share with the Pens (#12905). The
/// first Shape-mode pick carries over what Path mode had, so the single value an older settings file
/// wrote does not keep tying the two modes together after one of them is picked again.
pub(crate) fn set_path_op(app: &mut PhotocraftApp, op: &str) {
    if super::shapes::is_shape_tool(app.ui.tool) {
        app.ui.tool_options.shape_path_op = op.into();
        return;
    }
    if tool_in_shape_mode(app) {
        let carried = pen_path_mode_op(&app.ui.tool_options);
        app.ui.tool_options.pen_path_mode_op = Some(carried.to_string());
        app.ui.tool_options.pen_path_op = op.into();
    } else {
        app.ui.tool_options.pen_path_mode_op = Some(op.into());
    }
}

/// What the Path Operations menu's Merge Shape Components merges, as a command, its params and
/// the number of shape components there: with Path Selection or Direct Selection the path they
/// select in (with Direct Selection the one with selected anchors first); in Shape mode the
/// selected shape layer; in Path mode the path the Pen draws into (a targeted vector mask, the
/// selected path, else the Work Path).
pub(super) fn merge_target(app: &PhotocraftApp) -> Option<(&'static str, Value, usize)> {
    if matches!(app.ui.tool, Tool::PathSelection | Tool::DirectSelection) {
        let anchored = crate::path_components::selected(app).filter(|_| app.ui.tool == Tool::DirectSelection).map(|(r, p, _)| (r, p));
        let (r, p) = anchored.or_else(|| crate::direct_select::active_paths(app).into_iter().next())?;
        let mut params = r.params(app);
        // Path Selection's merge is the reference's "Combine Path Components" step (#13290).
        if app.ui.tool == Tool::PathSelection {
            params["stepName"] = json!("Combine Path Components");
        }
        return Some(("path.mergeShapeComponents", params, p.components().len()));
    }
    let st = app.session.active()?;
    if tool_in_shape_mode(app) {
        let id = st.active_layer?;
        let LayerContent::Shape(sh) = &st.doc.layer(id)?.content else { return None };
        return Some(("layer.combineShapes.mergeShapeComponents", json!({"layer": id.0}), sh.path.components().len()));
    }
    if let Some((id, p)) = targeted_vector_mask(app) {
        return Some(("path.mergeShapeComponents", json!({"name": "layer", "layer": id}), p.components().len()));
    }
    let name = app.ui.selected_path.clone().filter(|n| path_exists(&st.doc, n)).unwrap_or_else(|| "work".into());
    let path = if name == "work" { st.doc.work_path.as_ref() } else { st.doc.paths.iter().find(|p| p.name == name).map(|p| &p.path) }?;
    Some(("path.mergeShapeComponents", json!({"name": name}), path.components().len()))
}

// ---------------------------------------------------------------------------------------------
// Freeform Pen

/// [`freeform_finish_owned`]'s fit and commit of a Freeform Pen trace to the destination captured when the trace began.
/// A trace of another document commits nothing; a failed commit keeps the fitted path as a draft. Releasing within the
/// reach of the start point closes the path; a click draws nothing. The points at indices `straight` were ⌥-clicked: the
/// segment into each one stays straight.
pub(crate) fn freeform_finish_owned(app: &mut PhotocraftApp, points: &[[f64; 3]], straight: &[usize], owner: PenOwner) {
    freeform_finish_continued(app, points, straight, owner, None);
}

/// Fits a trace started at an end of an open subpath of the Work Path or the selected shape: `continuation` is the
/// subpath and its first or last knot. From the first knot the subpath is turned round, so the trace is always its new end;
/// with other contours in its shape component the commit turns it back ([`Resumed::turn_back`]).
pub(super) fn freeform_finish_continued(
    app: &mut PhotocraftApp,
    points: &[[f64; 3]],
    straight: &[usize],
    owner: PenOwner,
    continuation: Option<(usize, usize)>,
) {
    if !owner.valid(app) {
        return;
    }
    let trace: Vec<[f64; 2]> = points.iter().map(|p| [p[0], p[1]]).collect();
    let (Some(first), Some(last)) = (trace.first(), trace.last()) else { return };
    let zoom = app.point_zoom().max(0.01) as f64;
    // Photoshop closes a release within 3 screen px of the start on each axis, a square (#12830).
    let reach = 3.0 / zoom;
    // The trace must still be longer than the former 4 × 6 screen px to close: unchanged.
    let min_length = 24.0 / zoom;
    let length: f64 = trace.windows(2).map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1])).sum();
    let closed = near_start(first, last, reach) && length > min_length;
    let fit = f64::from(app.ui.tool_options.curve_fit);
    let (mut pen, closed) = if straight.is_empty() {
        let Some(sub) = photocraft_vector::trace::fit_trace(&trace, fit, closed) else { return };
        let knots = sub.knots.iter().map(edit_knot).collect();
        (PenPath { draft: EditSubpath::new(knots, sub.closed), ..Default::default() }, sub.closed)
    } else {
        fit_with_straight_segments(&trace, straight, fit, closed)
    };
    if let Some((subpath, knot)) = continuation
        && !closed
        // A trace back at the end it started from, however short, is not a continuation: it adds its own subpath.
        && !near_start(first, last, reach)
        && let Some(mut joined) = resume_end(app, subpath, knot)
        && let Some(far) = joined.draft.knots.first()
        && !near_start(&[far.anchor.x, far.anchor.y], last, reach)
        && let Some(join) = joined.draft.knots.last_mut()
    {
        // The recorded shared anchor is a corner; its incoming handle stays as it was.
        join.out_ctrl = join.anchor;
        join.smooth = false;
        joined.draft.knots.extend(pen.draft.knots.into_iter().skip(1));
        // A lone contour fills the same either way round; beside a hole, reversing it would fill the hole.
        if let Some(r) = joined.resumes.as_mut() {
            r.turn_back = knot == 0 && resume_target(app).is_some_and(|(_, _, path)| path.components().iter().any(|c| c.len() > 1 && c.contains(&subpath)));
        }
        pen = joined;
    }
    pen.owner = Some(owner);
    // A targeted vector mask takes the stroke whatever path is selected, so it is not a stroke into the Work Path.
    let into_work_path = pen.owner.as_ref().is_some_and(|o| !o.vector_mask && matches!(&o.target, super::PenTarget::Path { name, .. } if name == "work"));
    match commit_path_named(app, &pen, closed, true) {
        // Only a stroke into the Work Path arms ↩: a saved path or a new shape layer does not.
        Ok(_) => {
            app.ui.freeform_enter_ready = app.session.active().filter(|_| into_work_path).map(|st| (st.doc.id, st.revision));
        }
        Err(e) => {
            app.ui.pen = Some(PenPath { commit_failed: true, freeform_origin: true, ..pen });
            app.ui.status = e;
            app.ui.status_error = true;
        }
    }
}

/// Is the Freeform Pen's `end` within `reach` of its `start` on both axes?
fn near_start(start: &[f64; 2], end: &[f64; 2], reach: f64) -> bool {
    // The screen-to-document conversion runs in f32, so a release exactly `reach` off can land a hair past it.
    let reach = reach + 1e-3;
    (start[0] - end[0]).abs() <= reach && (start[1] - end[1]).abs() <= reach
}

/// A Freeform Pen trace with ⌥-clicked straight segments (into the points at `straight`): each
/// freehand run between them is fitted on its own, and the runs are joined by straight lines
/// between corner anchors. `close`: the release was near the start, so the last anchor becomes
/// the first one. The fitted last anchor is not tested again: fitting can move it past the reach.
fn fit_with_straight_segments(trace: &[[f64; 2]], straight: &[usize], fit: f64, close: bool) -> (PenPath, bool) {
    let mut cuts: Vec<usize> = straight.iter().copied().filter(|&i| i > 0 && i < trace.len()).collect();
    cuts.sort_unstable();
    cuts.dedup();
    cuts.push(trace.len());
    let mut knots: Vec<Knot> = Vec::new();
    let mut start = 0;
    for end in cuts {
        let run = trace.get(start..end).unwrap_or_default();
        let first = knots.len();
        match photocraft_vector::trace::fit_trace(run, fit, false) {
            Some(sub) => knots.extend(sub.knots.iter().map(edit_knot)),
            // A single click (or a run that never moved): one corner anchor.
            None => knots.extend(run.first().map(|p| Knot::corner(Point::new(p[0], p[1])))),
        }
        // Where a straight segment meets the run: a corner with no handle on that side.
        if first > 0
            && let Some(k) = knots.get_mut(first)
        {
            k.in_ctrl = k.anchor;
            k.smooth = false;
        }
        if end < trace.len()
            && let Some(k) = knots.last_mut()
        {
            k.out_ctrl = k.anchor;
            k.smooth = false;
        }
        start = end;
    }
    let closed = close && knots.len() > 3;
    if closed
        && let Some(last) = knots.pop()
        && let Some(k) = knots.first_mut()
    {
        k.in_ctrl = Point::new(last.in_ctrl.x - last.anchor.x + k.anchor.x, last.in_ctrl.y - last.anchor.y + k.anchor.y);
        k.smooth = false;
    }
    (PenPath { draft: EditSubpath::new(knots, closed), ..Default::default() }, closed)
}

#[cfg(test)]
use super::capture_pen_owner;
use super::{PenOwner, cancel_stale_pen};

/// Commits a draft with its captured owner: whether it went into the Work Path, or the refusal message on failure.
/// `freeform`, a Freeform Pen stroke, names the step of a document path or a new or continued shape layer; a continued
/// shape layer also keeps its Align Edges.
fn commit_path_named(app: &mut PhotocraftApp, pen: &PenPath, closed: bool, freeform: bool) -> Result<bool, String> {
    let Some(owner) = pen.owner.clone().filter(|o| o.valid(app)) else { return Err("Pen draft target is stale; no path was changed".into()) };
    let result = as_owner(app, &owner, |app| {
        let result = commit_path_current(app, pen, closed, freeform);
        if result.is_some() && matches!(owner.target, super::PenTarget::Shape { .. } | super::PenTarget::VectorMask(_)) {
            app.ui.selected_path = Some("layer".into());
        }
        result
    });
    result.ok_or_else(|| app.ui.status.clone())
}

/// Run `f` with the options, colours, active layer, Paths panel selection and vector mask target
/// the draft's `owner` captured when drawing began, then put the current ones back (the Paths
/// panel selection stays as `f` left it).
fn as_owner<R>(app: &mut PhotocraftApp, owner: &PenOwner, f: impl FnOnce(&mut PhotocraftApp) -> R) -> R {
    let options = std::mem::replace(&mut *app.ui.tool_options, owner.options.clone());
    let vector_mask = std::mem::replace(&mut app.ui.vector_mask_target, owner.vector_mask);
    // A saved path called "layer" stays the saved one through a commit that writes nothing (one anchor).
    app.ui.selected_path_saved = matches!(&owner.target, super::PenTarget::Path { name, append } if *append && name == "layer");
    app.ui.selected_path = match &owner.target {
        super::PenTarget::Path { name, append } => append.then(|| name.clone()),
        _ => None,
    };
    app.session.set_active_layer(owner.layer);
    let channel = app.session.active().map(|st| (st.channel_view.target, st.channel_view.all_inks));
    if let Some(st) = app.session.active_mut() {
        st.channel_view.all_inks = false;
        st.channel_view.target = if matches!(owner.target, super::PenTarget::VectorMask(_)) {
            photocraft_engine::channel_cmds::ChannelTarget::VectorMask
        } else {
            photocraft_engine::channel_cmds::ChannelTarget::Composite
        };
    }
    // A targeted channel shows its own pair (#28469): switch to the owner's target's first, so the colours
    // are borrowed from and given back to the same pair.
    app.session.sync_tools_quick_mask();
    let inks = app.session.tools.cmyk_roles[0];
    let foreground = std::mem::replace(&mut app.session.tools.foreground, owner.foreground);
    let background = std::mem::replace(&mut app.session.tools.background, owner.background);
    set_role_inks(app, owner.inks);
    let result = f(app);
    app.session.tools.foreground = foreground;
    app.session.tools.background = background;
    app.session.tools.cmyk_roles[0] = inks;
    if let (Some(st), Some((target, all_inks))) = (app.session.active_mut(), channel) {
        st.channel_view.target = target;
        st.channel_view.all_inks = all_inks;
    }
    app.session.sync_tools_quick_mask();
    *app.ui.tool_options = options;
    app.ui.vector_mask_target = vector_mask;
    result
}

fn set_role_inks(app: &mut PhotocraftApp, inks: [Option<[f32; 4]>; 2]) {
    for (role, inks) in inks.into_iter().enumerate() {
        if let Some(inks) = inks {
            app.session.tools.remember_role_cmyk(role, inks);
        } else {
            app.session.tools.clear_role_cmyk(role);
        }
    }
}

/// Make Shape on a Pen draft (#10934), as one History step: a draft begun in Shape mode is
/// committed (it is a shape already, and a resumed subpath keeps its layer's other subpaths);
/// otherwise a new shape layer, with the shape tools' fill and the Pen's stroke, of what the commit would
/// have made, worked out as the commit does, with the settings drawing began with.
pub(super) fn make_shape_from_draft(app: &mut PhotocraftApp, pen: &PenPath) -> Result<Value, String> {
    let owner = pen.owner.clone();
    if owner.as_ref().is_some_and(|o| !o.valid(app)) {
        return Err("Pen draft target is stale; no path was changed".into());
    }
    if owner.as_ref().is_some_and(|o| matches!(o.target, super::PenTarget::Shape { .. })) {
        return try_pen_commit(app, false).map(|_| Value::Null);
    }
    let selected = app.ui.selected_path.clone();
    let selected_saved = app.ui.selected_path_saved;
    let params = |app: &mut PhotocraftApp| {
        let (path, consume) = draft_shape_path(app, pen).ok_or_else(|| tl!("No document").to_string())?;
        let params = json!({"path": path, "consumeWorkPath": consume, "useAlignedRendering": app.ui.tool_options.align_edges, "fill": fill_param(app), "stroke": stroke_param(app)});
        Ok::<_, String>((params, consume))
    };
    let made = match &owner {
        Some(o) => as_owner(app, o, params),
        None => params(app),
    };
    app.ui.selected_path = selected;
    app.ui.selected_path_saved = selected_saved;
    let (params, consume) = made?;
    let r = app.run("path.toShape", params);
    if r.is_ok() && consume && app.ui.selected_path.as_deref() == Some("work") {
        app.ui.selected_path = None;
    }
    r
}

#[cfg(test)]
#[path = "freeform_history_name_tests.rs"]
mod freeform_history_name_tests;

#[cfg(test)]
#[path = "freeform_close_tolerance_tests.rs"]
mod freeform_close_tolerance_tests;

#[cfg(test)]
#[path = "pen_shape_first_click_tests.rs"]
mod pen_shape_first_click_tests;

#[cfg(test)]
#[path = "shape_open_path_fill_tests.rs"]
mod shape_open_path_fill_tests;

#[cfg(test)]
#[path = "pen_history_steps_tests.rs"]
mod pen_history_steps_tests;

#[cfg(test)]
#[path = "freeform_enter_deselects_tests.rs"]
mod freeform_enter_deselects_tests;
