use craft::behavior::EditEvent;
use craft::behavior::geometry::quad::BoxState;
use craft::behavior::kurbo::{Point, Vec2};
use craft::draw::ui::transform::{TransformEdit, TransformPreset, TransformRequest};
use craft::imaging::ui::transform_preview::PreviewTextures;

use super::begin::{fold_made, moving_layers, rect_to_quad_affine, take_back_made, warp_refusal};
use super::preview::Preparation;
use super::{
    Arc, DocId, FreeTransform, JobEvent, JobId, JobOutcome, LayerContent, LayerId, MadeLayer, OpenPreview, PhotocraftApp, SessionWarp, Several, Warp, json,
    preset_for_command, swap_mode_texels,
};

/// What Undo, Redo and Warp on type answer while the commit runs in the background (Free Transform, or Warp).
pub(super) const STILL_APPLYING: &str = "Free Transform is still being applied";

const STILL_WARPING: &str = "Warp is still being applied";

/// A smart object's box that no longer maps its source anywhere.
pub(super) const DEGENERATE_BOX: &str = "The transform box is degenerate";

/// Whether `layer` is a type layer with no Warp Text stored.
fn unwarped_type(app: &PhotocraftApp, layer: u64) -> bool {
    app.session.active().and_then(|st| st.doc.layer(LayerId(layer))).is_some_and(|l| matches!(&l.content, LayerContent::Text(text) if text.warp.is_none()))
}

/// The user applies the box (Enter, a double-click, the options bar, the Contextual Task Bar, a click that applies
/// it): as [`commit`], but a box that would turn the one live shape it moves into a regular path asks first
/// (#25350). What applies the box on its way to something else (another tool, layer or document, a save, a new
/// layer) needs it settled at once and calls [`commit`]: not measured in the reference, so it does not ask.
pub fn apply_box(app: &mut PhotocraftApp) {
    if let Some((layer, session)) = distorted_live_shape(app)
        && crate::dialogs::live_shape_prompt::ask_transform(app, layer, session)
    {
        return;
    }
    commit(app);
}

/// Applies the open warp the options bar was asked to apply in this pass (`warp_apply_waits`). The bar takes Enter before
/// the canvas reads its keys: applied there, an arrow of the same pass would move the layer after the warp instead of
/// the warp (#27831). A session that ended meanwhile (Escape) is left alone.
pub(crate) fn apply_waiting_warp(app: &mut PhotocraftApp) {
    if let Some(session) = app.warp_apply_waits.take()
        && app.ui.transform.as_ref().is_some_and(|t| t.id == session)
    {
        apply_box(app);
    }
}

/// How far, in pixels, the corners may be off a parallelogram and still count as one for the live shape question.
/// `edit.transform` keeps a shape live only for an exact one, however large the box: this leaves room for the float
/// noise of turning a box, and any drag of a corner is far above it.
const PARALLELOGRAM_NOISE: f64 = 1e-6;

/// The layer and session id of an open box that distorts one live shape layer: its corners are no longer a
/// parallelogram, which the shape's parameters can't describe. A move, scale, rotation or skew is not that, and Warp,
/// a box over several layers, a mask, a path and a selection were not measured: they apply as before.
fn distorted_live_shape(app: &PhotocraftApp) -> Option<(u64, u64)> {
    let t = app.ui.transform.as_ref()?;
    if !t.layers.is_empty() || t.selection || t.path.is_some() || t.target.is_some() || t.content_aware.is_some() {
        return None;
    }
    let warps = t.session.warp().is_some() || app.transform_preview.as_ref().is_some_and(|pv| pv.held.is_some());
    if warps || t.untouched() || committing(app).is_some() || transform_document(app) != app.active_doc_id().ok() {
        return None;
    }
    let r = t.session.rect();
    // The corners as the commit sends them.
    let quad = t.session.quad().map(|p| [whole_if_noise(p.x), whole_if_noise(p.y)]);
    let [a, b, c, d] = quad.map(|[x, y]| Point::new(x, y).to_vec2());
    if (a + c - b - d).hypot() <= PARALLELOGRAM_NOISE {
        return None;
    }
    // A box the engine can't map (three corners in line, a frame without an area) is refused by the commit: asking
    // first would offer a Yes that can only fail.
    photocraft_algo::transform::Homography::rect_to_quad([r.x0, r.y0, r.x1, r.y1], quad)?.inverse()?;
    Some((t.layer, t.id))
}

/// The live shape question's answer for the box of `session`: Yes applies it, No ends it as Esc does. A box that ended
/// or was applied meanwhile is left alone. `true` when the transform was applied, or is being applied.
pub(crate) fn answer_live_shape(app: &mut PhotocraftApp, session: u64, yes: bool) -> bool {
    if app.ui.transform.as_ref().is_none_or(|t| t.id != session) {
        return false;
    }
    if !yes {
        cancel(app);
        return false;
    }
    // Another document became active since the last frame, where `commit` would drop the box.
    let home = transform_document(app);
    if home != app.active_doc_id().ok() {
        return commit_in_home(app, home);
    }
    commit(app);
    app.ui.transform.is_none() || committing(app).is_some()
}

/// Whether the open box has to wait for the prompt that is open: Free Transform Points on a layer's path may have
/// to ask the live-shape question, which can't open over another one (a file just opened may ask its own). Left by
/// a switch, the box waits for that answer instead of being refused and dropped (#16902).
fn waits_for_prompt(app: &PhotocraftApp) -> bool {
    let path = app.ui.transform.as_ref().and_then(|t| t.path.as_ref());
    path.is_some_and(|p| crate::vector_ui::free_transform_point_anchors(p).is_some() && layer_path_target(p).is_some())
        && crate::dialogs::alerts::prompt_open(app)
}

pub fn commit(app: &mut PhotocraftApp) {
    if committing(app).is_some() {
        return;
    }
    let document = app.transform_preview.as_ref().map(|pv| pv.doc.id);
    if document.is_some_and(|id| app.session.active().is_none_or(|st| st.doc.id != id)) {
        if waits_for_prompt(app) {
            app.ui.status = tl!("Answer the open question first.").into();
            app.ui.status_error = true;
            return;
        }
        cancel(app);
        return;
    }
    let Some(mut t) = app.ui.transform.take() else { return };
    // A box opened later in this frame starts without a Properties click's hold on Enter (#18645).
    app.properties_transform_holds_enter = false;
    let mut preview = app.transform_preview.take();
    // Read before the session's commit. A smart object's box opens away from its frame's
    // corners, so compare against the opened placement and preserve the identity step (#17911).
    let smart_step = untouched_smart_step(app, &t);
    let (untouched, map) = (t.untouched(), t.doc_map());
    // The framework regards the source rectangle as identity. For a placed object it may be a
    // real edit from the opened placement, so keep its draft before the session closes it.
    let source_box_result = (t.placed.is_some() && !untouched && t.session.warp().is_none() && t.session.is_untouched())
        .then(|| (t.session.rect(), *t.session.state(), t.session.interpolation(), None));
    // A warp held under a box mode (#12493) is applied as the box has moved it, moved or not: the session sees only
    // its box, which may be untouched. A degenerate box carries it nowhere: refused, as `edit.transform` refuses it.
    if preview.as_ref().is_some_and(|pv| super::holds_warp(&t, pv) && super::held_warp(&t, pv).is_none()) {
        return keep_open(app, t, preview, DEGENERATE_BOX.into());
    }
    let held = preview
        .as_ref()
        .and_then(|pv| super::held_warp(&t, pv))
        .map(|warp| (t.session.rect(), *t.session.state(), t.session.interpolation(), Some(SessionWarp::new(warp, false))));
    let result = match t.session.commit() {
        TransformRequest::Apply(result) if !untouched => Some((result.rect, result.state, result.interpolation, result.warp)),
        TransformRequest::CloseUntouched => source_box_result,
        _ => None,
    };
    let result = held.or(result);
    // Type without a Warp Text opens at Arc 0 (#12499): left so, Enter adds no step and stores
    // no Warp Text. Type with one still goes to the engine, so it can be warped back to None.
    let result = result.filter(|r| !r.3.as_ref().is_some_and(|w| w.on_type && w.moved == Vec2::ZERO && w.warp.is_identity() && unwarped_type(app, t.layer)));
    if crate::frame_tool::frame_transform(&t) {
        app.frame_preview = None;
        if result.is_some() {
            let done = crate::frame_tool::transformed_frame(app, &t)
                .and_then(|transform| app.run("layer.frame.set", json!({"layer": t.layer, "transform": transform.m})));
            if let Err(error) = done {
                keep_open(app, t, preview, error);
            }
        }
        return;
    }
    let Some((result_rect, state, interpolation, warp)) = result else {
        if smart_step && untouched {
            add_untouched_step(app, &t);
        }
        return;
    };
    let rect = [result_rect.x0, result_rect.y0, result_rect.x1, result_rect.y1];
    let quad = state.quad.map(|p| [whole_if_noise(p.x), whole_if_noise(p.y)]);
    let interpolation = interpolation.id();
    // Type keeps its Warp Text and moves; the move of any other warp is in the warp it commits.
    let type_moved = warp.as_ref().filter(|w| w.on_type && w.moved != Vec2::ZERO).map(|w| w.moved);
    // A stored warp made flat goes as no warp: its flat grid is upright in the document, which under a rotated placement
    // is not flat over the source and would be stored as a warp (#27783). One the arrow keys moved is not flat.
    let warp = warp.map(|w| match (w.on_type, w.applied()) {
        (true, _) => w.warp,
        (false, applied) if w.replaces_stored && applied.is_identity() => Warp::none(applied.bounds),
        (false, applied) => applied,
    });
    // A smart object's box is over its source: what the commit applies is the change in document
    // space since the box opened, the preview rect's corners through it.
    let (rect, quad) = match (t.placed, map) {
        (Some(p), Some(m)) if warp.is_none() => {
            let b = p.frame;
            let mapped = [(b.x0, b.y0), (b.x1, b.y0), (b.x1, b.y1), (b.x0, b.y1)].map(|(x, y)| {
                let at = m.apply(Point::new(x, y));
                [at.x, at.y]
            });
            if mapped.iter().flatten().any(|v| !v.is_finite()) {
                return keep_open(app, t, preview, DEGENERATE_BOX.into());
            }
            ([b.x0, b.y0, b.x1, b.y1], mapped)
        }
        (Some(_), None) if warp.is_none() => return keep_open(app, t, preview, DEGENERATE_BOX.into()),
        _ => (rect, quad),
    };
    if t.selection {
        let mut p = json!({"rect": rect, "interpolation": interpolation});
        match &warp {
            Some(w) => p["warp"] = json!(w),
            None => p["quad"] = json!(quad),
        }
        if let Err(e) = app.run("select.transformSelection", p) {
            keep_open(app, t, preview, e);
        }
        return;
    }
    if let Some(target) = &t.path {
        // Transform Symmetry's box moves the painting symmetry, not a path of the document's (#17381).
        let symmetry = target.get("symmetry").is_some();
        let mut p = if symmetry { json!({}) } else { target.clone() };
        match &warp {
            // The box's own frame, so a selection with no area (one anchor) still warps over the box.
            Some(w) => {
                p["warp"] = json!(w);
                p["rect"] = json!(rect);
            }
            // Distort and Perspective map the path through the box (#3027).
            None => match rect_to_quad_affine(rect, quad) {
                Some(a) => p["matrix"] = json!(a.m),
                None => {
                    p["rect"] = json!(rect);
                    p["quad"] = json!(quad);
                }
            },
        }
        // Free Transform Points on a live shape's path turns it into a regular path: the same
        // question Direct Selection's drags ask first (#16902). Its Yes runs this transform; its No
        // changes nothing. The box closes either way. Another question already open means this one
        // can't be asked: the box stays, so the transform isn't dropped unasked.
        if crate::vector_ui::free_transform_point_anchors(&p).is_some()
            && let Some(layer) = layer_path_target(&p)
            && let Some(asked) = crate::dialogs::live_shape_prompt::ask_edit_dialog(app, crate::direct_select::PathRef::Layer(layer), "path.transform", &p)
        {
            if asked.is_err() {
                keep_open(app, t, preview, tl!("Answer the open question first.").into());
            }
            return;
        }
        if let Err(e) = app.run(if symmetry { "paint.transformSymmetry" } else { "path.transform" }, p) {
            keep_open(app, t, preview, e);
        }
        return;
    }
    let made = t.made;
    let r = if let Some(options) = &t.content_aware {
        crate::cas_transform::commit(app, &t, options)
    } else if let Some(w) = &warp {
        // The warp's bounds are the frame it was built over (a stored smart warp's, or Warp Text's).
        let mut p = json!({"layer": t.layer, "rect": w.bounds, "warp": w, "interpolation": interpolation});
        // Free Transform's warp toggle on a pixel layer is a Free Transform step (#17579).
        let pixels = app.session.active().and_then(|st| st.doc.layer(LayerId(t.layer))).is_some_and(|l| matches!(l.content, LayerContent::Raster(_)));
        if t.free_transform_warp && pixels {
            p["stepName"] = json!("Free Transform");
        }
        // In the warp's own edit, so one Undo takes both back however full the history is.
        if let Some(by) = type_moved {
            p["move"] = json!([by.x.round() as i32, by.y.round() as i32]);
        }
        // The layer may have been hidden after the box opened on it: the open box still commits (#28115).
        app.session.committing_warp_box = true;
        let warped = app.run("edit.transform.warp", p);
        app.session.committing_warp_box = false;
        warped
    } else {
        let mut p = json!({"rect": rect, "quad": quad, "interpolation": interpolation});
        if t.layers.is_empty() {
            p["layer"] = json!(t.layer);
        } else {
            p["layers"] = json!(t.layers);
        }
        if let Some(target) = &t.target {
            p["target"] = target.clone();
        }
        app.run("edit.transform", p)
    };
    // A large layer's warp runs in the background: the session stays until the job ends.
    if let Ok(v) = &r
        && let Some(job) = v.get("pending").and_then(serde_json::Value::as_bool).filter(|p| *p).and(v.get("job")).and_then(serde_json::Value::as_u64)
        && let Some(pv) = preview.as_mut()
    {
        pv.committing = Some(JobId(job));
        app.ui.transform = Some(t);
        app.transform_preview = preview;
        return;
    }
    match r {
        // Nothing changed (an untouched cylinder or Warp Text): no step to fold a copy into, so
        // it stays its own step, as for an untouched box.
        Ok(v) if v.get("changed") == Some(&json!(false)) => {}
        Ok(_) => finish(app, document, LayerId(t.layer), made, true),
        Err(e) => keep_open(app, t, preview, e),
    }
}

/// Edit › Transform Points › Rotate or Flip with no box open (#16902): while ⌘T would transform
/// the selected anchors of Direct Selection, Add or Delete Anchor Point, the preset turns only them, about the centre of the frame
/// the box would open over. A straight component's frame isn't widened to the box's one pixel, so its
/// anchors stay on the line (#20496). A live shape asks the live-shape question first. `None` when
/// the menu reads Transform (no eligible anchors): the preset then runs on the layer as before.
pub(crate) fn points_preset(app: &mut PhotocraftApp, id: &str) -> Option<Result<serde_json::Value, String>> {
    preset_for_command(id)?;
    if app.ui.transform.is_some() || !crate::vector_ui::free_transform_points(app) {
        return None;
    }
    let (mut p, path) = crate::vector_ui::free_transform_path(app)?;
    let (x0, y0, x1, y1) = crate::vector_ui::free_transform_point_bounds(&p, &path)?;
    let (sx, sy) = (x0 + x1, y0 + y1);
    let (cx, cy) = (sx / 2.0, sy / 2.0);
    // The engine's Rotate and Flip maps (`transform_preset`), about the anchors' frame.
    let m: [f64; 6] = match id {
        "edit.transform.rotate180" => [-1.0, 0.0, 0.0, -1.0, sx, sy],
        "edit.transform.rotate90Cw" => [0.0, 1.0, -1.0, 0.0, cx + cy, cy - cx],
        "edit.transform.rotate90Ccw" => [0.0, -1.0, 1.0, 0.0, cx - cy, cx + cy],
        "edit.transform.flipHorizontal" => [-1.0, 0.0, 0.0, 1.0, sx, 0.0],
        _ => [1.0, 0.0, 0.0, -1.0, 0.0, sy],
    };
    p["matrix"] = json!(m);
    if let Some(layer) = layer_path_target(&p)
        && let Some(asked) = crate::dialogs::live_shape_prompt::ask_edit_dialog(app, crate::direct_select::PathRef::Layer(layer), "path.transform", &p)
    {
        // The question's id, as the other menu items that open a question reply; another open
        // question means this one was not asked, and nothing moved.
        return Some(asked.map(crate::menus::dialog_reply).map_err(|_| tl!("Answer the open question first.").to_owned()));
    }
    Some(app.run("path.transform", p))
}

/// Edit › Transform › Rotate or Flip with no box open and the work path selected in the Paths panel
/// (#29734): they turn the path about its centre, with any tool, and leave the layer. A rotation's
/// step is named Rotate; the name of a flip's was not measured.
pub(crate) fn work_path_preset(app: &mut PhotocraftApp, id: &str) -> Option<Result<serde_json::Value, String>> {
    preset_for_command(id)?;
    if app.ui.transform.is_some() {
        return None;
    }
    crate::vector_ui::selected_work_path(app)?;
    let rotate = |degrees: i32| json!({"name": "work", "angle": degrees, "stepName": photocraft_engine::transform_cmds::ROTATE});
    let p = match id {
        "edit.transform.rotate180" => rotate(180),
        "edit.transform.rotate90Cw" => rotate(90),
        "edit.transform.rotate90Ccw" => rotate(-90),
        "edit.transform.flipHorizontal" => json!({"name": "work", "scaleX": -1}),
        _ => json!({"name": "work", "scaleY": -1}),
    };
    Some(app.run("path.transform", p))
}

/// The layer whose own path `path.transform`'s `params` name: a shape layer's path or a vector mask,
/// not a Type Path. The live-shape question asks only about a live shape layer
/// (`live_shape_prompt::ask_edit`).
fn layer_path_target(params: &serde_json::Value) -> Option<u64> {
    if params.get("name").and_then(serde_json::Value::as_str) != Some("layer") || params.get("typePath").is_some() {
        return None;
    }
    params.get("layer").and_then(serde_json::Value::as_u64)
}

/// Whether an untouched box of `t` still adds a step when applied: Free Transform's box on one smart object, as the
/// reference's does (measured 2026-11-29: an embedded smart object, Free Transform and Enter, or the options bar's
/// commit, adds "Free Transform" with the layer unchanged; on a pixel layer nothing; Esc nothing). Checked before the
/// session's commit. Everything not measured closes without a step as before: other layer kinds, several layers, a
/// selection, a path, a mask or channel, a placed or copied layer, the Edit › Transform modes and the Warp phase.
/// (Edit › Transform › Scale counts as Free Transform here.)
fn untouched_smart_step(app: &PhotocraftApp, t: &FreeTransform) -> bool {
    use craft::behavior::geometry::TransformMode;
    use craft::draw::ui::transform::TransformPhase;
    t.layers.is_empty()
        && !t.selection
        && t.path.is_none()
        && t.target.is_none()
        && t.made.is_none()
        && t.content_aware.is_none()
        && matches!(t.session.current_mode(), TransformMode::Free | TransformMode::Scale)
        && t.session.phase() == TransformPhase::Box
        && !crate::frame_tool::frame_transform(t)
        && app.session.active().and_then(|st| st.doc.layer(LayerId(t.layer))).is_some_and(|l| matches!(l.content, LayerContent::Smart(_)))
}

/// The step an untouched box on a smart object adds ([`untouched_smart_step`]): an identity transform, so the layer, its
/// contents and its placement stay as they are. A refusal (a locked layer) ends the box without a step.
fn add_untouched_step(app: &mut PhotocraftApp, t: &FreeTransform) {
    let p = json!({"layer": t.layer, "matrix": [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]});
    if let Err(e) = app.run("edit.transform", p) {
        app.ui.status = e;
    }
}

/// How far from a whole pixel a box corner may be and still count as on it. The box turns by
/// sine and cosine, so Rotate 90° and 180° leave a few ulps (about 1e-13 px) on corners that
/// belong on the grid, and the warp then gives the layer an extra empty row or column (#16759).
/// A drag at the highest zoom moves the box by hundredths of a pixel, far above this.
const GRID_NOISE: f64 = 1e-9;

/// `v` rounded to the nearest whole pixel when it is only float noise away from it; any real
/// fraction is kept.
fn whole_if_noise(v: f64) -> f64 {
    let whole = v.round();
    if (v - whole).abs() < GRID_NOISE { whole } else { v }
}

/// A click outside the box, at `at` in document units (`ApplyBy::ClickOutside`). `near`: within the zone around a
/// Free Transform box ([`super::draw`]), where a layer's box stays open wherever the click lands (measured in the
/// reference application, #28323). For what was not measured there (Transform Selection, a path or mask target,
/// artboard documents, a turned box, the other modes) clicking the pasteboard or another layer's pixels commits, and
/// a click where only the Background has pixels leaves the box open (#11100). The commit
/// doesn't pick the layer under the click: as in the reference application, that takes a second click (#8208). A click
/// moves nothing, so there is no box to restore.
pub fn apply_click(app: &mut PhotocraftApp, at: Point, near: bool) {
    let at = [at.x, at.y];
    let Some(t) = app.ui.transform.as_ref() else { return };
    if near && distance_decides(app, t) {
        return;
    }
    if on_pasteboard(app, at) || on_other_layer(app, t, at) {
        apply_box(app);
    }
}

/// A plain press past the box's rotation zone, at `at` in document units: it applies a layer transform wherever it
/// lands, also where only the Background has pixels (measured in the reference application, #25012). Not measured,
/// so the click rule of [`apply_click`] stays: Transform Selection, a path or mask target, and artboard documents.
pub fn apply_far_press(app: &mut PhotocraftApp, at: Point) {
    let Some(t) = app.ui.transform.as_ref() else { return };
    if distance_decides(app, t) {
        apply_box(app);
    } else {
        apply_click(app, at, false);
    }
}

/// Whether only the distance to the box decides what a click outside it does, not what lies under the pointer: for a
/// layer's box in a document that shows no artboards (#25012, #28323).
fn distance_decides(app: &PhotocraftApp, t: &FreeTransform) -> bool {
    let layer_box = !t.selection && t.path.is_none() && t.target.is_none();
    layer_box && app.session.active().is_some_and(|st| boards_span(&st.doc).is_none())
}

/// Commits the Frame tool's auto-opened session when one of this pass's `edits` ends a box gesture, and clears the
/// flag. It reads only the edits it is given, so a second pass of a frame commits nothing the first one did.
/// `true` when it committed.
pub fn auto_commit(app: &mut PhotocraftApp, edits: &[TransformEdit<SessionWarp>]) -> bool {
    let ends_gesture = edits.iter().any(|e| matches!(e, TransformEdit::Box(EditEvent::Commit { .. })));
    if !ends_gesture || !app.ui.frame_tool.auto_transform {
        return false;
    }
    app.ui.frame_tool.auto_transform = false;
    commit(app);
    true
}

/// Whether a document point is on the pasteboard: outside the document, or in an artboard document
/// outside the bounding box of its visible boards, also within the canvas size (#17019).
fn on_pasteboard(app: &PhotocraftApp, p: [f64; 2]) -> bool {
    let Some(st) = app.session.active() else { return false };
    if let Some(span) = boards_span(&st.doc) {
        return p[0].is_finite() && p[1].is_finite() && !span.contains(p[0].floor() as i32, p[1].floor() as i32);
    }
    p[0] < 0.0 || p[1] < 0.0 || p[0] >= f64::from(st.doc.size.width) || p[1] >= f64::from(st.doc.size.height)
}

/// The bounding box of the visible artboards, `None` without one. Measured in the reference
/// application (#17019): with boards shown, a click applies the box only outside it; a click inside
/// keeps the box open, on a board, in a gap between boards, and on a loose layer's pixels there.
fn boards_span(doc: &photocraft_doc::Document) -> Option<photocraft_geom::Rect> {
    doc.layers.iter().filter(|l| l.visible).filter_map(|l| l.artboard()).map(|a| a.rect).reduce(|a, b| a.union(&b))
}

/// Whether a document point lands on pixels of a layer the box doesn't move: the frontmost hit
/// there, skipping the moved layers and fully locked ones as Auto-Select does, is a visible
/// top-level layer that is not the Background (visible as the canvas draws it: under View › Show
/// Active Layer Only the layers the view hides have no pixels there). As measured in the reference application
/// (#11100, #8208), a click there commits a layer transform and leaves the selection as it was;
/// a second click picks that layer. Not measured, so the box stays open as before: Transform
/// Selection, a path or mask target, and hidden, locked or grouped layers (also when a grouped
/// layer covers a top-level one at the click).
fn on_other_layer(app: &PhotocraftApp, t: &FreeTransform, p: [f64; 2]) -> bool {
    if t.selection || t.path.is_some() || t.target.is_some() || !p[0].is_finite() || !p[1].is_finite() {
        return false;
    }
    let Some(st) = app.session.active() else { return false };
    let doc = &st.doc;
    // With boards shown only the pasteboard applies the box (#17019).
    if boards_span(doc).is_some() {
        return false;
    }
    // The layers the commit moves: `edit.transform` takes the link group along as it is then, so a
    // layer linked after the box opened counts as moved too.
    let moved = photocraft_engine::transform_cmds::box_targets(doc, &moving_layers(t));
    let moved = |id: photocraft_doc::LayerId| id.0 == t.layer || moved.contains(&id);
    // Under View › Show Active Layer Only (#9705) only the pixels the canvas draws count: a click where only a layer the
    // view hides has pixels is a click on the empty canvas.
    let drawn = super::preview::covers_of(st, doc);
    // `as` saturates out-of-range floats; `layers_at` returns nothing off the canvas.
    photocraft_engine::pick_cmds::layers_at(&drawn, p[0].floor() as i32, p[1].floor() as i32)
        .into_iter()
        .find(|id| !moved(*id) && !doc.effective_locks(*id).all)
        .is_some_and(|id| !doc.is_background(id) && doc.layers.iter().any(|l| l.id == id && l.artboard().is_none()))
}

/// After the transform landed or not: fold the layer the session made into its step, or take it
/// back.
fn finish(app: &mut PhotocraftApp, document: Option<DocId>, layer: LayerId, made: Option<MadeLayer>, landed: bool) {
    let (Some(made), Some(document)) = (made, document) else { return };
    if landed {
        fold_made(app, document, layer, made);
    } else {
        take_back_made(app, document, layer);
    }
}

fn saves_document(id: &str) -> bool {
    matches!(
        id,
        "file.save" | "file.saveAs" | "file.saveACopy" | "file.export.exportAs" | "file.export.quickExportAsPng" | "layer.exportAs" | "layer.quickExportAsPng"
    )
}

fn opens_export_dialog(id: &str) -> bool {
    matches!(id, "file.export.exportAs" | "layer.exportAs")
}

/// The document the open transform box stands on. A box whose commit still runs in the background stays open after the
/// user switched to another document.
pub(crate) fn transform_document(app: &PhotocraftApp) -> Option<DocId> {
    app.ui.transform.as_ref()?;
    app.transform_preview.as_ref().map(|preview| preview.doc.id)
}

pub(crate) fn unsaved_transform(app: &PhotocraftApp) -> Option<DocId> {
    let transform = app.ui.transform.as_ref()?;
    let has_unsaved_change = match (transform.session.warp(), &transform.warp_opening) {
        (Some(_), Some(_)) => transform.warp_differs_from_opening(),
        _ => !transform.untouched(),
    };
    let has_unsaved_change = has_unsaved_change || super::holds_bend(app);
    (committing(app).is_some() || has_unsaved_change).then(|| transform_document(app)).flatten()
}

/// An interactive Save commits the visible box before reading pixels. An automation
/// caller can commit explicitly before saving; its authorization covers one command.
pub(crate) fn commit_for_save(app: &mut PhotocraftApp, from_control: bool) -> Result<Option<JobId>, String> {
    // The live-shape question holds a transform the file would miss (#16902): Save waits for the answer.
    let unanswered = |app: &PhotocraftApp| crate::dialogs::live_shape_prompt::open_question(app).map(|_| tl!("Answer the open question first.").to_owned());
    if let Some(why) = unanswered(app) {
        return Err(why);
    }
    if transform_document(app).is_none_or(|doc| app.active_doc_id().ok() != Some(doc)) {
        return Ok(None);
    }
    if from_control || app.automation_input || app.session.authorize.is_some() {
        return Err(tl!("Commit or cancel the transform first").into());
    }
    if app.after_transform_commit.is_some() || crate::discard_ui::waiting_for_transform(app) {
        return Err(tl!("Free Transform is still being applied; try again when it has finished.").into());
    }
    commit(app);
    if let Some(job) = committing(app) {
        return Ok(Some(job));
    }
    if app.ui.transform.is_some() {
        return Err(if app.ui.status.is_empty() { tl!("The transform couldn't be applied.").into() } else { app.ui.status.clone() });
    }
    // The commit asked the question instead of transforming.
    unanswered(app).map_or(Ok(None), Err)
}

pub(crate) fn before_save(app: &mut PhotocraftApp, id: &str, params: &serde_json::Value) -> Option<Result<serde_json::Value, String>> {
    if !saves_document(id) || transform_document(app).is_none_or(|doc| app.active_doc_id().ok() != Some(doc)) {
        return None;
    }
    // Only the save commands take format choices.
    let bad_choices = if id.starts_with("file.save") { crate::FormatChoices::from_params(params, id).err() } else { None };
    if let Some(error) = bad_choices {
        return Some(Err(error));
    }
    match commit_for_save(app, false) {
        Ok(None) => None,
        Ok(Some(_)) => {
            app.after_transform_commit = Some((id.to_string(), params.clone()));
            Some(Ok(serde_json::Value::Null))
        }
        Err(error) => Some(Err(error)),
    }
}

/// The job applying the transform, while it runs.
pub(crate) fn committing(app: &PhotocraftApp) -> Option<JobId> {
    app.transform_preview.as_ref().and_then(|pv| pv.committing)
}

/// A job ended (see [`crate::jobs_ui`]): when it was the commit, the session ends with it. Its
/// status and errors are reported like any job's.
pub fn on_job_event(app: &mut PhotocraftApp, e: &JobEvent) {
    if super::begin::on_prepared(app, e) {
        return;
    }
    if committing(app) != Some(e.id) {
        return;
    }
    let after = app.after_transform_commit.take();
    let (Some(t), Some(mut pv)) = (app.ui.transform.take(), app.transform_preview.take()) else { return };
    // A refused commit (a result over the pixel budget, #3773) keeps a usable box open, as
    // inline. If its preview also failed or the user switched away (another document included),
    // end it as Esc would.
    if let JobOutcome::Failed(msg) = &e.outcome {
        let failed_preview = matches!(pv.preparation, Preparation::Failed);
        let elsewhere = app.session.active().is_none_or(|st| st.doc.id != pv.doc.id);
        pv.committing = None;
        keep_open(app, t, Some(pv), msg.clone());
        if failed_preview || elsewhere || switched_away(app) {
            cancel(app);
        }
        let ctx = app.ctx().clone();
        crate::discard_ui::transform_finished(app, &ctx, e.id, false);
        return;
    }
    // The session ends here; a box opened later in this frame starts without a Properties click's hold (#18645).
    app.properties_transform_holds_enter = false;
    let document = pv.doc.id;
    let landed = matches!(e.outcome, JobOutcome::Done(_));
    // An untouched warp adds no step to fold a copy into, as inline: folding would drop the step before the copy.
    let unchanged = matches!(&e.outcome, JobOutcome::Done(v) if v.get("changed") == Some(&json!(false)));
    if !unchanged {
        finish(app, Some(document), LayerId(t.layer), t.made, landed);
    }
    let ctx = app.ctx().clone();
    crate::discard_ui::transform_finished(app, &ctx, e.id, landed);
    let Some((id, params)) = after.filter(|_| landed) else { return };
    let result = if opens_export_dialog(&id) {
        // The dialog reads the active document when it previews and exports, so it stays on this one.
        app.refocus(document).and_then(|()| crate::menus::invoke(app, &ctx, &id, params))
    } else if saves_document(&id) {
        app.with_document(document, |app| crate::menus::invoke(app, &ctx, &id, params))
    } else if app.active_doc_id().ok() == Some(document) {
        app.run(&id, params)
    } else {
        return;
    };
    if let Err(e) = result {
        crate::notices::error(app, e);
    }
}

/// A commit the engine refused (a result over the pixel budget, #3773): the box stays open as it
/// was, with the reason in the status bar, so the transform can be changed or cancelled. A copy or
/// a placed layer it made goes only when it is cancelled.
fn keep_open(app: &mut PhotocraftApp, t: FreeTransform, preview: Option<OpenPreview>, e: String) {
    app.ui.transform = Some(t);
    app.transform_preview = preview;
    app.ui.status = e;
    app.ui.status_error = true;
}

/// A transform whose layer or document went away (undo, close) ends silently; picking another tool
/// or selecting another layer (Layers panel, ⌘-click, the control channel) applies it, so the box
/// never stays on a layer that is no longer the active one (#1400). Checked every frame and before
/// each pointer event, so a press with a tool chosen just before it (`ui.pointer`'s `tool`) goes to
/// that tool.
pub fn end_if_left(app: &mut PhotocraftApp) {
    end_left_box(app);
    crate::dialogs::live_shape_prompt::close_if_box_ended(app);
}

fn end_left_box(app: &mut PhotocraftApp) {
    let Some(t) = &app.ui.transform else { return };
    if committing(app).is_some() {
        return;
    }
    let Some(st) = app.session.active() else { return cancel(app) };
    if waits_for_prompt(app) {
        return;
    }

    let layer = LayerId(t.layer);
    let made = t.made;
    let preview_doc_id = app.transform_preview.as_ref().map(|pv| pv.doc.id);
    let switched_document = preview_doc_id.is_some_and(|id| id != st.doc.id);

    let editing_placed_smart_object = switched_document
        && made == Some(MadeLayer::Place)
        && preview_doc_id
            .is_some_and(|parent_id| app.session.smart_links.iter().any(|link| link.parent == parent_id && link.child == st.doc.id && link.layer == layer));

    if editing_placed_smart_object {
        app.properties_transform_holds_enter = false;
        app.ui.transform = None;
        app.transform_preview = None;
    } else if switched_document {
        commit_in_home(app, preview_doc_id);
    } else if moving_layers(t).iter().any(|id| st.doc.layer(*id).is_none()) || st.doc.layer(layer).is_none() {
        cancel(app);
    } else if switched_away(app) {
        commit(app);
        // Picking another tool or layer can't leave a refused transform open: it ends, as Esc would.
        // A commit still running in the background isn't refused: cancelling it would throw the
        // transform away (and a dropped file with it, #5665). It ends the session when it lands,
        // or ends it as Esc would if it is refused then (`on_job_event`).
        if app.ui.transform.is_some() && committing(app).is_none() {
            cancel(app);
        }
    }
}

/// Another document became active while the box was open (a tab, File › New or Open, a dropped
/// file): the box applies in its own document, as switching tools does, so a placed file stays
/// there (#9735). A refused commit, or a box whose document or layers went away, ends as Esc would.
/// A commit still running in the background ends the session when it lands (`on_job_event`). `true` when the box was
/// applied, or is being applied.
fn commit_in_home(app: &mut PhotocraftApp, home: Option<DocId>) -> bool {
    let Some(t) = &app.ui.transform else { return false };
    let current = app.session.active_index();
    let index = home.and_then(|id| app.session.documents().iter().position(|st| st.doc.id == id));
    let intact = index
        .and_then(|i| app.session.documents().get(i))
        .is_some_and(|st| st.doc.layer(LayerId(t.layer)).is_some() && moving_layers(t).iter().all(|id| st.doc.layer(*id).is_some()));
    let Some(index) = index.filter(|_| intact) else {
        cancel(app);
        return false;
    };
    // The commit's view sync sees the box's document become active again. The user did not switch
    // to it, so what a switch resets (Crop's Fill, #10894) stays as the user's document had it.
    let (fill, viewed) = (app.ui.tool_options.crop.fill, app.path_document.clone());
    let used = app.session.use_order();
    app.session.set_active(index);
    commit(app);
    let applied = app.ui.transform.is_none() || committing(app).is_some();
    if !applied {
        cancel(app);
    }
    if let Some(current) = current {
        app.session.set_active(current);
        app.session.restore_use_order(used);
        app.ui.tool_options.crop.fill = fill;
        app.path_document = viewed;
    }
    applied
}

/// Another tool picked, or (outside Transform Selection) another layer selected or the selected
/// layers changed, since the box opened: the session ends ([`end_if_left`], #1400, #11101).
fn switched_away(app: &PhotocraftApp) -> bool {
    let (Some(t), Some(st)) = (&app.ui.transform, app.session.active()) else { return false };
    let opened = app.transform_preview.as_ref().and_then(|pv| pv.follow.as_ref()).and_then(|f| f.selected.as_deref());
    app.transform_preview.as_ref().is_some_and(|pv| pv.tool != app.ui.tool)
        || (!t.selection && st.active_layer.is_some_and(|active| active.0 != t.layer))
        || selected_layers_changed(st, t, opened)
}

/// A layer's box no longer matches the Layers panel's selection it opened with (`opened`): a layer
/// was added to the selection or taken out of it, a group's child included. Photoshop applies the
/// box first, to the layers it moves, and doesn't open it again (#11101). The selection itself is
/// compared, not the layers the box moves: those also hold the layers linked to it (#11217) and
/// leave out the children of a selected group. Boxes over a selection, a mask or channel, a path,
/// a placed file or Content-Aware Scale don't follow the selection.
fn selected_layers_changed(st: &photocraft_engine::DocState, t: &FreeTransform, opened: Option<&[LayerId]>) -> bool {
    if t.selection || t.target.is_some() || t.path.is_some() || t.made == Some(MadeLayer::Place) || t.content_aware.is_some() {
        return false;
    }
    let Some(opened) = opened else { return false };
    let mut now = st.selected_layers().to_vec();
    now.sort_unstable();
    now != opened
}

/// Edits made while the box is open show in the preview at once, not only after the commit
/// (#1384): the moving layer's opacity, fill and visibility tint the moving pixels, and the
/// document under them (other layers, and the part of the layer a selection leaves behind) is
/// rebuilt from the current one. The moving pixels keep the session's. Called before the canvas
/// reads the preview, so it never caches a revision with the old preview.
pub fn follow_edits(app: &mut PhotocraftApp) {
    if let Err(error) = follow_background_colour(app) {
        crate::notices::error(app, error);
    }
    let authorize = super::preview_authorization(app);
    let max_side = super::begin::texture_limit(app, app.ctx());
    let (Some(t), Some(pv)) = (&app.ui.transform, app.transform_preview.as_mut()) else { return };
    if !pv.ready() {
        return;
    }
    let Some(follow) = pv.follow.as_mut() else { return };
    let Some(st) = app.session.active().filter(|st| st.doc.id == pv.doc.id && (st.revision != follow.revision || super::preview::view_of(st) != follow.view))
    else {
        return;
    };
    let view = super::preview::view_of(st);
    let view_changed = view != follow.view;
    let ids = moving_layers(t);
    let mut pd = (*st.doc).clone();
    for id in &ids {
        let (Some(_), Some(moving)) = (st.doc.layer(*id), pv.doc.layer(*id)) else { return };
        if let Some(l) = pd.layer_mut(*id) {
            l.content = moving.content.clone();
            l.visible = l.visible && !follow.hidden.contains(id);
        }
    }
    if let (Some(a), Some(top)) = (pv.above.as_mut(), ids.last()) {
        a.rebuild(&super::preview::covers_of(st, &st.doc), *top);
        a.hide_in(&mut pd.layers);
    }
    // A clipping mask made or released while the box is open changes the group it previews with,
    // and a blend mode set that reaches the layers under the box is composited over them (#11588).
    // `clip` is there only for a layer moving whole, the one case the composite previews.
    let mut bare = None;
    if let Some(c) = pv.clip.as_mut() {
        c.follow(&st.doc, LayerId(t.layer));
        c.hide_in(&mut pd);
        // A layer composited only for its unlinked mask (#4560) is styled already, but its texels
        // still hold the adjustments over it, which the group's composite now applies itself.
        // So does one that a layer over it now blends with: it is composited in its place (#27067).
        let moving = LayerId(t.layer);
        let in_place = super::in_place::needed(&st.doc, moving);
        let blends = c.grouped() || crate::transform_fx::blends_with_backdrop(&st.doc, moving) || in_place;
        if blends && !pv.bare {
            let session = pv.session;
            pv.styled.get_or_insert_with(|| craft::imaging::ui::transform_preview::StyledPreview::new(format!("transform-{session}-styled")));
            pv.bare = true;
            bare = Some(c.frame());
        } else if pv.bare && !super::preview::bare_texels(&st.doc, moving, Some(c)) {
            // Nothing composites the layer any more: its texels carry the adjustments over it again.
            pv.bare = false;
            bare = Some(c.frame());
        } else if pv.bare && pv.in_place_texels != in_place {
            // Composited already, but it began (or ceased) to need its place in the stack: the groups around
            // it are in its texels only where the in-place composite does not put them back.
            bare = Some(c.frame());
        }
        pv.in_place_texels = in_place;
    }
    // The selected pixels of a layer are composited only in its place in the stack.
    let moving = LayerId(t.layer);
    let lifts = t.layers.is_empty() && pv.clip.is_none() && pv.content_aware.is_none() && !follow.hidden.contains(&moving);
    if let Some(a) = pv.above.as_ref().filter(|_| lifts)
        && pv.bare != super::in_place::needed(&st.doc, moving)
    {
        pv.bare = !pv.bare;
        if super::preview::adjusts(&st.doc, moving)
            && let Some(lifted) = super::preview::lifted_pixels(&st.doc, moving)
        {
            let [x0, y0, x1, y1] = t.rect_array().map(|v| v.round() as i32);
            let frame = photocraft_geom::Rect::new(x0, y0, x1, y1);
            let (image, uv) = super::preview::preview_image(&st.doc, moving, Some(&lifted), frame, a.max_side(), pv.bare, &[]);
            let pixels = craft::imaging::ui::transform_preview::PreviewPixels::new(image, uv);
            pv.textures = craft::imaging::ui::transform_preview::PreviewTextures::new(&mut app.texture_serials, format!("transform-{}", pv.session), pixels);
        }
    }
    // A mask given to a group around the layer clips the moving pixels in place (#27058), also those
    // of a selected part, which have no `clip`. The composite takes the texels as they are: they hold no
    // opacity, fill or group's mask, nor a style given to the layer since they were read.
    let pixels_move = t.layers.is_empty() && !t.selection && t.target.is_none() && t.path.is_none();
    let plain = pixels_move && t.content_aware.is_none() && !crate::frame_tool::frame_transform(t) && pv.styled.is_none();
    if plain && crate::transform_fx::in_group_with_mask(&st.doc, LayerId(t.layer)) {
        pv.styled = Some(craft::imaging::ui::transform_preview::StyledPreview::new(format!("transform-{}-styled", pv.session)));
    }
    // A flattened layer's texels (type, shapes, smart objects, groups) may hold the adjustments over
    // it, which the composite now applies: prepare them again without, over the same rectangle. So do
    // a pixel layer's, once they are adjusted. And with the adjustments when the composite is gone.
    if let Some((b, max_side)) = bare {
        let authorize = pv.source_authorize.or(authorize);
        reread_texels(&mut app.texture_serials, pv, t.session.warp().is_some(), st, authorize, LayerId(t.layer), (b, max_side));
    }
    // View › Show Active Layer Only turned on or off under the box, or showing another layer: the adjustments over the
    // moving layer that its texels take are the ones the view draws (#9705). Texels read bare take none. In Warp, the
    // box's texels are kept for leaving it and Warp draws them with the unlinked masks applied
    // (`keep_placed_masks_in_warp` in begin.rs): both are made again.
    if view_changed
        && bare.is_none()
        && !pv.bare
        && let Some(frame) = pv.clip.as_ref().map(super::clip::ClipPreview::frame)
        && pv.doc.layer(LayerId(t.layer)).is_some_and(|l| !matches!(l.content, LayerContent::Smart(_)))
        && super::preview::adjusts(&st.doc, LayerId(t.layer))
    {
        let authorize = pv.source_authorize.or(authorize);
        reread_texels(&mut app.texture_serials, pv, t.session.warp().is_some(), st, authorize, LayerId(t.layer), frame);
    }
    // The same for the pixels a selection lifted out of a pixel layer: read them again from the document, as the box
    // read them when it opened (`prepare_layer`), with the adjustments the view draws now.
    if view_changed
        && pv.clip.is_none()
        && pv.several.is_none()
        && t.layers.is_empty()
        && t.target.is_none()
        && t.path.is_none()
        && let Some(layer) = st.doc.layer(LayerId(t.layer)).filter(|l| !photocraft_engine::transform_cmds::moves_whole(l))
        && let (Some(sel), Some(surf)) = (st.doc.selection.as_ref(), layer.surface())
        && super::preview::adjusts(&st.doc, layer.id)
        && let Ok((part, _)) = photocraft_engine::transform_cmds::split_selected(surf, sel)
    {
        let b = photocraft_engine::transform_cmds::transform_frame_of(&st.doc, &[layer.id]);
        let how = super::preview::Texels { view, ..super::preview::Texels::flat(super::preview::Flat::box_phase(false)) };
        let ((image, uv), _) = super::preview::moving_preview_image(&st.doc, layer.id, Some(&part), b, max_side, how, &[]);
        let pixels = craft::imaging::ui::transform_preview::PreviewPixels::new(image, uv);
        pv.textures = craft::imaging::ui::transform_preview::PreviewTextures::new(&mut app.texture_serials, format!("transform-{}", pv.session), pixels);
    }
    // Several layers' opacity, fill, visibility and styles are in their composite: composite them
    // again when an edit changed how they look, or View › Show Active Layer Only changed which of them it draws.
    if let Some(sv) = pv.several.as_mut() {
        let authorize = pv.source_authorize.or(authorize);
        let shown = super::preview::covers_of(st, &st.doc);
        let now =
            photocraft_engine::smart_cmds::with_source_context(st.link_path(), authorize, || Several::shown(&shown, &sv.ids, &sv.lifted, &mut sv.unfiltered));
        let blended = sv.stack.is_none() && ids.last().is_some_and(|top| super::has_uncovered_over(&st.doc, *top));
        if blended {
            sv.stack = Some(Vec::new());
            let session = pv.session;
            pv.styled.get_or_insert_with(|| craft::imaging::ui::transform_preview::StyledPreview::new(format!("transform-{session}-styled")));
        }
        if blended || now.layers != sv.moving.layers {
            sv.moving = now;
            pv.textures = sv.render(&mut app.texture_serials);
        }
    }
    if t.layers.is_empty()
        && let Some(live) = st.doc.layer(LayerId(t.layer))
    {
        pv.opacity = if live.visible { live.opacity * live.fill_opacity } else { 0.0 };
    }
    // A group composited in its place in the stack shows the live layers in it: a smart object shown or
    // edited since the box opened is drawn without its smart filters too.
    if t.layers.is_empty()
        && let Some(group) = st.doc.layer(LayerId(t.layer)).filter(|l| matches!(l.content, LayerContent::Group(_)))
        && (super::in_place::blends_through(group, st.doc.mode) || crate::transform_fx::in_styled_masked_group(&st.doc, group.id))
    {
        let authorize = pv.source_authorize.or(authorize);
        photocraft_engine::smart_cmds::with_source_context(st.link_path(), authorize, || {
            super::preview::render_unfiltered(&st.doc, group, &mut pv.unfiltered);
        });
    }
    if let Some(follow) = pv.follow.as_mut() {
        follow.revision = st.revision;
        follow.view = view;
    }
    pv.doc = Arc::new(pd);
}

/// Reads the moving texels of layer `id` again for an edit that changed how they are read (a composite began or
/// stopped laying the layer's look on them), over the box's rectangle `b`; in Warp (`in_warp`), or with a warp held,
/// Warp's texels too, made as Warp made them.
fn reread_texels(
    serials: &mut craft::ui::primitives::Serials,
    pv: &mut super::OpenPreview,
    in_warp: bool,
    st: &photocraft_engine::DocState,
    authorize: Option<crate::services::AutomationAuthorizeFn>,
    id: LayerId,
    (b, max_side): (photocraft_geom::Rect, usize),
) {
    let Some(moving) = pv.doc.layer(id).map(|l| l.content.clone()) else { return };
    let mut doc = (*st.doc).clone();
    if let Some(l) = doc.layer_mut(id) {
        l.content = moving;
    }
    // Hidden now, the layer or its groups may be shown again: the visibility hides the preview.
    super::clip::show_with_ancestors(&mut doc, id);
    let (session, bare_now, view) = (pv.session, pv.bare, super::preview::view_of(st));
    // Letters outside a text box stay in the texels, which keep the area they are drawn over.
    // Smart objects stay without their smart filters. Those that go back into their place in the stack have
    // no groups around them in their texels.
    let flat = super::preview::Flat::box_phase(bare_now).in_place(super::in_place::needed(&doc, id));
    // Warp, and a warp held under a box mode, can draw texels of their own, made as Warp made them; the box's are
    // then kept for leaving it, and the other way around in a box mode.
    let stored_warp = pv.other_texels.as_ref().is_some_and(|o| o.stored_warp);
    let masks = super::begin::warp_masks(&doc, id);
    let warp_text = matches!(doc.layer(id).map(|l| &l.content), Some(LayerContent::Text(text)) if text.warp.is_some());
    // Warp Text is paired also after Warp was left: a Redo into it swaps the texels back.
    let paired = pv.other_texels.is_some() || warp_text || (!masks.is_empty() && (in_warp || pv.held.is_some()));
    let box_rect = match &pv.other_texels {
        Some(o) if in_warp => o.texture_rect,
        _ => pv.texture_rect,
    };
    let ((image, uv), bounds) = super::preview::moving_preview_image(
        &doc,
        id,
        None,
        box_rect.unwrap_or(b),
        max_side,
        super::preview::Texels { view, ..super::preview::Texels::flat(flat) },
        &pv.unfiltered,
    );
    let warp_read = if !(in_warp || paired) {
        None
    } else if stored_warp {
        // The source without the stored warp, over the warp's bounds. One that can't be rendered again keeps
        // the texels it has.
        let bounds = doc.layer(id).and_then(photocraft_engine::warp_cmds::smart_warp_doc_space).map(|w| w.bounds);
        bounds.zip(super::begin::without_smart_warp(&doc, id, st.link_path(), authorize)).and_then(|(r, plain)| {
            let area = photocraft_geom::Rect::new(r[0].round() as i32, r[1].round() as i32, r[2].round() as i32, r[3].round() as i32);
            (!area.is_empty()).then(|| super::preview::warp_preview_image(&super::preview::drawn_in(&plain, view), id, area, max_side, bare_now))
        })
    } else if let Some(LayerContent::Text(text)) = doc.layer(id).map(|l| &l.content) {
        // Type without its Warp Text, over the bounds that one bends.
        let plain = super::begin::without_type_warp(&doc, id);
        let ink = plain.layer(id).map(|l| photocraft_engine::transform_cmds::transform_bounds(&plain, l)).filter(|area| !area.is_empty());
        let area = ink.map(|ink| photocraft_engine::warp_cmds::type_warp_box(&doc, text).map_or(ink, |b| b.doc));
        area.map(|area| super::preview::warp_preview_image(&super::preview::drawn_in(&plain, view), id, area, max_side, bare_now))
    } else {
        // An ordinary Warp goes on with the box's texels (a stored warp and smart filters as the box shows
        // them), the masks it leaves in place in them.
        let mut image = image.clone();
        for mask in &masks {
            mask.clip_image(&mut image, uv, bounds);
        }
        Some((image, uv))
    };
    let mut textures = |name: String, image, uv| PreviewTextures::new(serials, name, craft::imaging::ui::transform_preview::PreviewPixels::new(image, uv));
    let boxed = textures(format!("transform-{session}"), image, uv);
    let warped = warp_read.map(|(image, uv)| textures(format!("transform-{session}-warp"), image, uv));
    // The session's mode takes `textures`, the other mode's are kept.
    let (shown, kept) = if in_warp { (warped, paired.then_some(boxed)) } else { (Some(boxed), warped) };
    if stored_warp && !in_warp && kept.is_none() {
        // The source can't be rendered without its warp any more: Warp's texels stay, the right shape for a Redo into
        // Warp, but are marked stale, so that picking Warp from the menu reads them anew.
        if let Some(o) = pv.other_texels.as_mut() {
            o.stale = true;
        }
    }
    if let Some(kept) = kept {
        match pv.other_texels.as_mut() {
            Some(o) => {
                o.texture = kept;
                o.stale = false;
            }
            None => {
                // A pair made now: the area past the frame goes with the box's texels.
                let texture_rect = if in_warp { pv.texture_rect.take() } else { None };
                pv.other_texels = Some(super::OtherTexels { texture: kept, texture_rect, stored_warp: false, stale: false });
            }
        }
    }
    if let Some(shown) = shown {
        pv.textures = shown;
    }
}

/// Shows the background colour picked while the box is open where the selected part of the Background was: the
/// commit fills that area with the colour of its own time. A running commit has its colour already.
fn follow_background_colour(app: &mut PhotocraftApp) -> Result<(), String> {
    let Some(pv) = app.transform_preview.as_mut().filter(|pv| pv.ready() && pv.committing.is_none()) else { return Ok(()) };
    let old_key = pv.key();
    let Some(part) = pv.vacated.as_mut() else { return Ok(()) };
    let Some(fill) = photocraft_engine::transform_cmds::Vacated::of(&part.source, part.layer, app.session.tools.background) else { return Ok(()) };
    if fill == part.fill {
        part.failed = None;
        return Ok(());
    }
    // A colour that failed isn't read and filled again on every draw: another colour (or the one shown) is.
    if part.failed == Some(fill) {
        return Ok(());
    }
    let (Some(surf), Some(sel)) = (part.source.layer(part.layer).and_then(|l| l.surface()), &part.source.selection) else { return Ok(()) };
    let rest = match fill.split(surf, sel) {
        Ok((_, rest)) => rest,
        Err(error) => {
            part.failed = Some(fill);
            return Err(error.to_string());
        }
    };
    if let Some(shown) = Arc::make_mut(&mut pv.doc).layer_mut(part.layer).and_then(|l| l.surface_mut()) {
        *shown = rest;
    }
    (part.fill, part.failed) = (fill, None);
    part.changes += 1;
    if let Some(open) = app.transform_area.as_mut().filter(|open| open.key == old_key) {
        open.key = pv.key();
    }
    Ok(())
}

pub fn cancel(app: &mut PhotocraftApp) {
    if app.ui.transform.as_ref().is_some_and(crate::frame_tool::frame_transform) {
        app.frame_preview = None;
    }
    // A frame drag's session (frame or content) ends here; a later one must not commit on release.
    app.ui.frame_tool.auto_transform = false;
    // Esc while the commit runs cancels the job; the session ends when it does.
    if let Some(job) = committing(app) {
        crate::jobs_ui::cancel(app, job);
        return;
    }
    app.properties_transform_holds_enter = false;
    let transform = app.ui.transform.take().map(|mut t| {
        let _ = t.session.discard();
        t
    });
    let preview = app.transform_preview.take();
    if let (Some(t), Some(pv)) = (transform, preview)
        && t.made.is_some()
    {
        take_back_made(app, pv.doc.id, LayerId(t.layer));
    }
}

/// Save for Web (Legacy): refused under an open box, as it would export without the preview (#6737).
pub(crate) const SAVE_FOR_WEB: &str = "file.export.saveForWebLegacy";

/// Layer › Copy CSS: refused under an open box too, as it would copy the bounds from before it.
const COPY_CSS: &str = photocraft_engine::layer_css_cmds::ID;

/// Layer › Copy SVG: refused under an open box for the same reason (#18300).
const COPY_SVG: &str = photocraft_engine::layer_svg_cmds::ID;

/// File › Share: refused under an open box too, as it would share the committed pixels without the box.
/// Both ids: the menu and options-bar one, and the engine command the control channel can call.
const SHARE_MENU: &str = "file.export.shareJpg";
const SHARE: &str = "file.export.share";

/// Why [`greys_layer_menu`] greys a command (English; the status bar shows it translated).
pub(crate) const COMMIT_FIRST: &str = "Commit or cancel the transform first";

/// Whether an open transform box greys `id`: the whole Layer menu, as in the reference application, because its
/// commands would act on the layers from before the box (#27896). The Merge rows' Alt variants, Stamp Visible and Stamp
/// Down, have no row of their own and go with them.
pub(crate) fn greys_layer_menu(app: &PhotocraftApp, id: &str) -> bool {
    static LAYER_MENU: std::sync::LazyLock<std::collections::HashSet<&str>> = std::sync::LazyLock::new(|| {
        // Where `menus::base_rows` takes the menu's rows from: the catalogue, the shell's and the engine's commands.
        let catalog = crate::menu_catalog::CATALOG.iter().map(|&(path, _, _, id)| (path, id));
        let shell = crate::menus::UI_COMMANDS.iter().map(|&(id, _, path, _)| (path, id));
        let engine = photocraft_engine::command_specs().iter().map(|c| (c.menu, c.id));
        let rows = catalog.chain(shell).chain(engine).filter(|(path, _)| path.first() == Some(&"Layer")).map(|(_, id)| id);
        // Show All Effects has no row of its own: `menu_rows` swaps it in for Hide All Effects.
        let swapped = std::iter::once("layer.layerStyle.showAllEffects");
        rows.flat_map(|id| std::iter::once(id).chain(photocraft_engine::stamp_cmds::alt_variant(id))).chain(swapped).collect()
    });
    app.ui.transform.is_some() && LAYER_MENU.contains(id)
}

/// While transforming, Undo and Redo apply to the box: `Some(enabled)` for those commands (and
/// Toggle Last State, which would change the document under the box, and View › Pattern Preview while the
/// box holds or prepares a layer it made, [`holds_made_layer`]), `None` for the rest.
pub fn is_enabled(app: &PhotocraftApp, id: &str) -> Option<bool> {
    if (matches!(id, "edit.freeTransform" | "edit.freeTransformCopy") || id.starts_with("edit.transform."))
        && crate::vector_ui::free_transform_path(app).is_none()
        && crate::canvas::multiple_color_target(app)
    {
        return Some(false);
    }
    // Pattern Preview waits for a box that made its own layer, also while it is still preparing.
    if id == PATTERN_PREVIEW && holds_made_layer(app) {
        return Some(false);
    }
    let t = app.ui.transform.as_ref()?;
    // One box over several layers doesn't warp (#6501), nor one over a group (#16731) or a layer linked to the
    // Background (#28320), and not while its commit runs either.
    if matches!(
        id,
        "edit.transform.warp"
            | "layer.smartObjects.warp"
            | "edit.transform.splitWarpCrosswise"
            | "edit.transform.splitWarpHorizontally"
            | "edit.transform.splitWarpVertically"
            | "edit.transform.removeWarpSplit"
            | "edit.transform.convertWarpAnchorPoint"
    ) && warp_refusal(app).is_some()
    {
        return Some(false);
    }
    // Also while the commit is still being applied, when the document has the old pixels (#27059).
    if super::holds_clipboard(app, id) {
        return Some(false);
    }
    if committing(app).is_some() {
        return box_command(id).then_some(false);
    }
    match id {
        // Content-Aware Scale's box only scales: no switching it to another transform or Warp.
        "edit.freeTransform" | "edit.freeTransformCopy" if t.content_aware.is_some() => Some(false),
        i if i.starts_with("edit.transform.") && t.content_aware.is_some() => Some(false),
        "edit.undo" => Some(t.session.can_undo() && !undo_leaves_opening_warp(app)),
        "edit.redo" => Some(t.session.can_redo()),
        // No Toggle Last State, history jump or Content Credentials switch (#27779) under the box, and one box at a time.
        "edit.toggleLastState" | "history.selectState" | "file.setContentCredentials" | "edit.contentAwareScale" | "edit.puppetWarp" => Some(false),
        // Save for Web exports the committed document and would ignore the pending box (#6737).
        // Copy CSS and Copy SVG, likewise, would copy the layers' bounds from before the box.
        SAVE_FOR_WEB | COPY_CSS | COPY_SVG | SHARE_MENU | SHARE => Some(false),
        // Rotate and Flip turn the box (not while warping, where the mesh is the box).
        _ if preset_for_command(id).is_some() => Some(t.session.warp().is_none()),
        // Editable type can't be distorted (#2630, as #2701 rules for the menus outside a box).
        "edit.transform.distort" | "edit.transform.perspective" if moves_type(app, t) => Some(false),
        _ => None,
    }
}

/// View › Pattern Preview, which records a "Pattern Preview" history state.
const PATTERN_PREVIEW: &str = "view.patternPreview";

/// Whether the active document has a box that made its own layer (Free Transform Copy, a placed file), open or still
/// preparing. Cancel takes that layer back only while its creation is the latest history step, and the commit folds it
/// into the transform only when the step before the transform made it, so a Pattern Preview state in between would leave
/// the layer behind (#32398). An ordinary box has no such layer: the toggle runs under it.
fn holds_made_layer(app: &PhotocraftApp) -> bool {
    let active = app.active_doc_id().ok();
    let open = app.ui.transform.as_ref().is_some_and(|t| t.made.is_some()) && transform_document(app) == active;
    let preparing = app.transform_preparing.as_ref().is_some_and(|p| p.made.is_some() && Some(p.layer.0) == active);
    open || preparing
}

/// Does the box move an editable type layer (not its selection outline, a lone mask or a path)?
pub(super) fn moves_type(app: &PhotocraftApp, t: &FreeTransform) -> bool {
    !t.selection
        && t.target.is_none()
        && t.path.is_none()
        && app.session.active().is_some_and(|st| moving_layers(t).iter().any(|id| st.doc.layer(*id).is_some_and(photocraft_engine::transform_cmds::holds_type)))
}

/// While transforming, the box owns the history for every caller (menus, shortcuts, the control
/// channel, MCP): Undo and Redo step through it, and Toggle Last State and History state jumps,
/// which would change the document under the box, are refused. Edit › Transform's Rotate and
/// Flip turn the box itself, as in Photoshop, instead of the layer under it; committing stays
/// with ↩ and the options bar. View › Pattern Preview is refused while a box that made its own layer is open or
/// preparing ([`holds_made_layer`]) and while a commit runs; under an ordinary box it works.
/// The commands the open box answers itself ([`is_enabled`], [`intercept`]).
pub(super) fn box_command(id: &str) -> bool {
    matches!(
        id,
        "edit.undo"
            | "edit.redo"
            | "edit.toggleLastState"
            | "file.setContentCredentials"
            | "edit.contentAwareScale"
            | "edit.puppetWarp"
            | PATTERN_PREVIEW
            | SAVE_FOR_WEB
            | COPY_CSS
            | COPY_SVG
            | SHARE_MENU
            | SHARE
    ) || preset_for_command(id).is_some()
        || is_image_rotation(id)
}

/// Image > Image Rotation: the canvas turns and flips.
fn is_image_rotation(id: &str) -> bool {
    id.starts_with("image.imageRotation.")
}

/// `None` for other commands or when not transforming.
pub fn intercept(app: &mut PhotocraftApp, id: &str, params: &serde_json::Value) -> Option<Result<serde_json::Value, String>> {
    // Also while a box that made a layer is still preparing: there is no open box yet, and the state would sit on top of the layer.
    if id == PATTERN_PREVIEW && committing(app).is_none() && holds_made_layer(app) {
        return Some(Err("Commit or cancel the transform first".into()));
    }
    let warping = app.ui.transform.as_ref()?.session.warp().is_some();
    if saves_document(id) && transform_document(app) == app.active_doc_id().ok() {
        return Some(Err(tl!("Commit or cancel the transform first").into()));
    }
    if committing(app).is_some() {
        return box_command(id).then(|| Err(if warping { STILL_WARPING } else { STILL_APPLYING }.into()));
    }
    match id {
        "edit.undo" => Some(Ok(step(app, false))),
        "edit.redo" => Some(Ok(step(app, true))),
        "edit.toggleLastState"
        | "history.selectState"
        | "file.setContentCredentials"
        | "edit.contentAwareScale"
        | "edit.puppetWarp"
        | SAVE_FOR_WEB
        | COPY_CSS
        | COPY_SVG
        | SHARE_MENU
        | SHARE => Some(Err("Commit or cancel the transform first".into())),
        // Image Rotation would turn the canvas under the box, which would stay where it was (#30410). The items stay
        // enabled, as in the reference application, and a click changes nothing.
        _ if is_image_rotation(id) && transform_document(app) == app.active_doc_id().ok() => Some(Err("Commit or cancel the transform first".into())),
        _ => {
            let preset = preset_for_command(id)?;
            if warping {
                return Some(Err("Commit or cancel the transform first".into()));
            }
            if let Err(error) = photocraft_engine::check_command_parameter_keys(id, params) {
                return Some(Err(error.to_string()));
            }
            let now = app.nudge_bundle.now;
            let bar_click = params.get(TASK_BAR_CLICK).and_then(serde_json::Value::as_bool) == Some(true);
            if let Some(t) = app.ui.transform.as_mut() {
                let preset = on_screen(preset, t.session.state());
                // Task bar clicks in a row are one undo step (#19622); menu presets stay one each.
                if bar_click {
                    t.session.apply_grouped_preset(preset);
                } else {
                    t.session.apply(TransformEdit::Preset(preset), now);
                }
            }
            Some(Ok(json!({"transform": app.ui.transform})))
        }
    }
}

/// The parameter the Contextual Task Bar's Rotate and Flip buttons send with their preset: clicks in
/// a row, with no other edit of the box between them, undo as one step (#19622).
pub(crate) const TASK_BAR_CLICK: &str = "_taskBar";

/// A flip mirrors the box as it lies on screen (#19621). With the box's top and bottom edges
/// upright and both side edges level (a quarter turn either way), Flip Vertical mirrors along the
/// box's own X axis and Flip Horizontal along its Y; other angles, and a skewed or distorted box
/// with any edge off that shape (#20787), flip along the box's own axes as before.
pub(crate) fn on_screen(preset: TransformPreset, b: &BoxState) -> TransformPreset {
    let q = &b.quad;
    // The edge's angle off the horizontal, folded into 0..=90 degrees; `None` for a collapsed edge.
    let tilt = |from: usize, to: usize| {
        let d = q[to] - q[from];
        (d.is_finite() && d.hypot() > 1e-9).then(|| {
            let a = d.atan2().to_degrees().abs();
            a.min(180.0 - a)
        })
    };
    let is = |from, to, want: f64| tilt(from, to).is_some_and(|a| (a - want).abs() < 1e-6);
    let upright = is(0, 1, 90.0) && is(3, 2, 90.0) && is(0, 3, 0.0) && is(1, 2, 0.0);
    match preset {
        TransformPreset::FlipVertical if upright => TransformPreset::FlipHorizontal,
        TransformPreset::FlipHorizontal if upright => TransformPreset::FlipVertical,
        other => other,
    }
}

/// Whether the next Undo would take back the Warp phase the Warp command opened the session with. The session
/// records entering Warp as its first step; the box before it was never shown, so Undo does not go there (#29243).
fn undo_leaves_opening_warp(app: &PhotocraftApp) -> bool {
    let (Some(t), Some(pv)) = (app.ui.transform.as_ref(), app.transform_preview.as_ref()) else { return false };
    if !pv.opened_in_warp || t.session.warp().is_none() {
        return false;
    }
    // Tried on a copy: a change not yet at rest is a step of its own only once `undo` records it.
    let mut before = t.session.clone();
    before.undo() && before.warp().is_none() && !before.can_undo()
}

/// Undo (or redo) one step of the open session; nothing mid-drag or with no step to take.
fn step(app: &mut PhotocraftApp, redo: bool) -> serde_json::Value {
    if !redo && undo_leaves_opening_warp(app) {
        return serde_json::Value::Null;
    }
    let Some(t) = app.ui.transform.as_mut() else { return serde_json::Value::Null };
    let had_warp = t.session.warp().is_some();
    // The warp a step out of Warp mode leaves: a Redo's may be a hold (a box mode picked in Warp mode, #12493), an
    // Undo's the warp a held one went on as.
    let leaving = t.session.warp().map(|w| (w.applied(), w.flat_grid()));
    let was_held = app.transform_preview.as_ref().is_some_and(|pv| pv.held.is_some());
    let moved = if redo { t.session.redo() } else { t.session.undo() };
    if !moved {
        return serde_json::Value::Null;
    }
    let (now_warp, start, can_redo) = (t.session.warp().is_some(), t.quad_array(), t.session.can_redo());
    if let Some(pv) = app.transform_preview.as_mut() {
        // Across the Warp boundary, a stored warp's edit shows other texels (begin.rs): the step
        // brings its own box, so only the texels swap.
        if had_warp != now_warp {
            swap_mode_texels(pv);
        }
        // A hold lives beside the session: an Undo back into Warp mode takes the warp back from it and notes whether
        // it undid one, and the Redo of that step holds the warp again, as `hold_warp` does, instead of dropping it.
        if !redo && !had_warp && now_warp {
            pv.held = None;
            pv.redo_holds.push(was_held);
        }
        if redo && had_warp && !now_warp && pv.redo_holds.pop() == Some(true) {
            pv.held = leaving.clone().map(|(warp, flat)| super::HeldWarp { warp, flat, start });
        }
        // Warp mode back on a held warp (`enter_warp`): its Undo holds the warp again, its Redo takes it back.
        if !redo && had_warp && !now_warp {
            pv.held = pv.resumed.iter().rev().find(|(warp, _)| leaving.as_ref().is_some_and(|(left, _)| warp == left)).map(|(_, held)| held.clone());
        }
        if redo && !had_warp && now_warp {
            pv.held = None;
        }
        if !can_redo {
            pv.redo_holds.clear();
        }
    }
    json!({"transform": app.ui.transform})
}

#[cfg(test)]
#[path = "live_shape_question_tests.rs"]
mod live_shape_question_tests;

#[cfg(test)]
#[path = "warp_history_name_tests.rs"]
mod warp_history_name_tests;

#[cfg(test)]
#[path = "../../transform_flip_after_rotate_tests.rs"]
mod transform_flip_after_rotate_tests;

#[cfg(test)]
#[path = "../../transform_bar_clicks_undo_tests.rs"]
mod transform_bar_clicks_undo_tests;

#[cfg(test)]
#[path = "../../transform_rotate180_readout_tests.rs"]
mod transform_rotate180_readout_tests;
