//! From the overlay's reports to engine commands. `vector_ui::show_paths` shows the one
//! `BezierOverlay` of the path tools and hands its output here: each edit that ends (a `Commit`
//! or a `Set`) becomes at most one command, as does the Insert key, and a delete becomes one
//! `path.deleteAnchor` per anchor. Edits to the Pen path being drawn change the pen draft instead.
//!
//! A pass applies only its own output, so a second pass of a frame applies nothing twice.

use craft::behavior::kurbo::{Point, Vec2};
use craft::behavior::{EditEvent, PointerButton};
use craft::draw::ui::pen::{BezierHit, BezierOutput, EditPath, HandleSide, KnotRef, PathEdit, PathSelection};
use craft::keymap::Mods;
use craft::ui::canvas::CanvasSpace;
use egui::Pos2;
use serde_json::{Value, json};

use super::{DirectSelection, Owner, PathRef, keep_after_command};
use crate::PhotocraftApp;
use crate::nudge_bundle::Seen;
use crate::state::Tool;

/// The pointer of one overlay pass in document pixels: where a primary press of the pass went
/// down on this canvas, where the pass's release went up (the latest position without one), and whether
/// the pass has a primary release.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct PassPointer {
    pub(crate) press: Option<Point>,
    pub(crate) release: Option<Point>,
    /// Whether the pass has a primary release.
    pub(crate) released: bool,
    /// The press is the tool's own: on the canvas itself, not on a surface, a scroll bar or the rotation compass over it, and not a Space pan.
    pub(crate) press_for_tool: bool,
}

impl PassPointer {
    /// The pointer of `frame` on the canvas `ui` shows in `space`; a press elsewhere is none of this canvas's, and
    /// neither is one on the window chrome in `chrome` (the scroll bars and the rotation compass: they share the
    /// canvas's layer, so the layer check cannot tell them from the canvas).
    pub(crate) fn of(frame: &craft::ui::runtime::pointer::PointerFrame, space: &CanvasSpace, chrome: &[egui::Rect], ui: &egui::Ui) -> Self {
        let view = &space.view;
        let press = frame.press.filter(|p| p.button == PointerButton::Primary && view.rect.contains(p.origin));
        let off_chrome = press.is_some_and(|p| !chrome.iter().any(|rect| rect.contains(p.origin)));
        let on_canvas = off_chrome && press.is_some_and(|p| ui.ctx().layer_id_at(p.origin).is_none_or(|top| top == ui.layer_id()));
        Self {
            press: press.map(|p| view.to_doc(p.origin)),
            release: frame.pick_pos.map(|p| view.to_doc(p)),
            released: frame.release == Some(PointerButton::Primary),
            press_for_tool: on_canvas && !space.space_held(),
        }
    }
}

/// Applies the reports of one overlay pass. `refs` are the refs of the `EditPath`s the pass showed
/// (`edit_paths`); a report names its path by key, and only a key of `refs` is applied.
pub(crate) fn apply(app: &mut PhotocraftApp, output: &BezierOutput, refs: &[PathRef], tool: Tool, mods: Mods, pointer: PassPointer) {
    // A copy dragged back to where it began adds nothing, so the selection of its anchors names anchors that do not
    // exist: the selection from before the release stays. Only the pass that commits the drag is held back; the press
    // of a segment drag selects in its own pass.
    let commits = output.edit.events.iter().any(|event| matches!(event, EditEvent::Commit { .. }));
    let empty_copy = commits && matches!(&output.change, Some(PathEdit::DuplicateSubpath { by, .. }) if !moved(by.x, by.y));
    // A copy that is refused (the 4096-knot limit, a live shape that asks first, a gesture of another revision) adds
    // nothing either: the selection and owner from before the release come back when the document is as it was.
    let held_back = (commits && !empty_copy && matches!(&output.change, Some(PathEdit::DuplicateSubpath { .. })))
        .then(|| (app.ui.direct_selection.clone(), Owner::current(app)));
    if let Some(selection) = output.select.as_ref().filter(|_| !empty_copy)
        && select(app, selection)
    {
        // The next Delete is the path's (#33113), not the last clicked anchor's.
        surrender_focus(output);
    }
    if pointer.press.is_some() {
        app.ui.direct_selection.press_at = pointer.press;
        // A ⌘-press on an anchor picks it also when it was selected already, which reports no selection (#33474).
        // One that lands elsewhere (a marquee that covers no anchor, one Escape cancels) picks nothing.
        if mods.cmd && matches!(output.hover, Some(BezierHit::Anchor { .. })) {
            app.ui.direct_selection.after_delete = false;
        }
        // The Curvature overlay takes a press only on an anchor, which it selects, or on a segment.
        let on_anchor = tool == Tool::CurvaturePen && mods == Mods::NONE && output.select.as_ref().is_some_and(|selection| selection.anchors.len() == 1);
        app.ui.direct_selection.pressed_anchor = on_anchor.then_some(output.edit.response.id);
        // The press selects what it lands on, unless that is selected already: then the part under it names the path.
        let hit = output.select.as_ref().and_then(|s| s.path).or_else(|| output.hover.as_ref().map(|h| h.path()));
        app.ui.direct_selection.pressed = hit.filter(|_| !output.pressed_empty).and_then(|key| known(key, refs));
    }
    let mut commit = false;
    let mut dragged = false;
    let mut named_mods = mods;
    for event in &output.edit.events {
        match event {
            EditEvent::Begin { .. } => {
                app.ui.direct_selection.pressed = None;
                app.ui.direct_selection.editing = Owner::current(app);
                app.ui.direct_selection.editing_mods = mods;
                app.ui.direct_selection.editing_overlay = Some(output.edit.response.id);
                app.ui.direct_selection.pressed_anchor = None;
            }
            // A gesture runs only on the document, revision and target it began on, with the modifiers it began with.
            EditEvent::Commit { .. } => {
                let began = app.ui.direct_selection.editing.take();
                commit = began.is_some() && began == Owner::current(app);
                dragged = true;
                named_mods = std::mem::take(&mut app.ui.direct_selection.editing_mods);
            }
            EditEvent::Cancel { .. } => {
                app.ui.direct_selection.editing = None;
                app.ui.direct_selection.pressed_anchor = None;
            }
            EditEvent::Set { .. } => {
                commit = true;
                // An arrow-key nudge: the clock its run of nudges is measured by (`nudge`).
                app.nudge_bundle.now = output.edit.response.ctx.input(|i| i.time);
            }
            _ => {}
        }
    }
    if commit && let Some(change) = &output.change {
        let pointer_move = app.ui.direct_selection.press_at.zip(pointer.release).map(|(press, release)| release - press);
        let copy = held_back.as_ref().map(|_| {
            let ds = app.ui.direct_selection.clone();
            DirectSelection { editing: None, editing_mods: Mods::default(), editing_overlay: None, press_at: None, ..ds }
        });
        change_path(app, change, refs, tool, named_mods, dragged, Release { shift: mods.shift, pointer_move, copy });
    }
    if let Some((before, owner)) = held_back
        && Owner::current(app) == owner
    {
        let ds = std::mem::take(&mut app.ui.direct_selection);
        app.ui.direct_selection =
            DirectSelection { editing: ds.editing, editing_mods: ds.editing_mods, editing_overlay: ds.editing_overlay, press_at: ds.press_at, ..before };
    }
    if pointer.released && app.ui.direct_selection.pressed_anchor.take_if(|overlay| *overlay == output.edit.response.id).is_some() && output.change.is_none() {
        curvature_click(app, refs);
    }
    if let Some(delete) = &output.delete
        && let Some(r) = known(delete.path, refs)
    {
        let anchors: Vec<[usize; 2]> = delete.anchors.iter().map(|k| [k.subpath, k.knot]).collect();
        if app.ui.tool == Tool::CurvaturePen && delete.segments {
            curvature_delete(app, r, &anchors);
        } else {
            let expected = anchor_count(app, r).checked_sub(anchors.len());
            delete_anchors(app, r, &anchors, delete.segments);
            // All of them went and nothing is left selected: the keyboard goes back to the canvas, or the overlay's focused
            // anchor keeps taking the next Delete, which is the path's (`delete_key_edits_path`), and does nothing with it
            // (#33084).
            if delete.segments
                && repeats_delete(app.ui.tool)
                && matches!(r, PathRef::Saved(_) | PathRef::Work)
                && app.ui.direct_selection.anchors.is_empty()
                && expected == Some(anchor_count(app, r))
            {
                surrender_focus(output);
            }
        }
    }
    if let Some((key, knot, t)) = output.insert
        && let Some(r) = known(key, refs)
    {
        insert(app, r, knot, t);
    }
    if let Some((hit, at)) = &output.context {
        context(app, hit, *at, tool, mods);
    }
    if let Some(at) = output.context_empty {
        open_menu(app, at, tool, mods, None);
    }
    // With ⌘ the press is Direct Selection's marquee, which hides nothing.
    if output.pressed_empty && tool == Tool::DeleteAnchorPoint && !mods.cmd {
        hide_anchors(app);
    }
    // The overlay reports no press off the paths under Convert Point: one that reached no part of a path and did nothing.
    let off_paths = pointer.press_for_tool && output.hover.is_none() && output.select.is_none() && output.edit.events.is_empty();
    if off_paths && tool == Tool::ConvertPoint && !mods.cmd {
        deselect_anchors(app);
    }
    if output.pressed_empty && mods.cmd && app.ui.pen.is_some() {
        // A ⌘-press off the path being drawn ends it, which becomes editable, as in Photoshop; a
        // refused commit keeps the draft and says why.
        crate::vector_ui::pen_commit(app, false);
    }
    // A press that ends elsewhere is no click; the release also reaches the passes of the document's other canvases.
    if pointer.released
        && let Some((press, release)) = app.ui.direct_selection.press_at.zip(pointer.release)
        && press.distance(release) <= crate::path_components::press_tolerance(app)
    {
        activate_clicked(app, press, output.clicked_empty);
    }
}

/// A Direct Selection click on another layer's shape makes that layer the active one (#33489): on its path (`pressed`),
/// or inside it, where the overlay reports a click off every path (`off_paths`). It waits for the release, as the
/// overlay's parts go by the order of the paths, which the active layer changes: a drag would lose its press.
fn activate_clicked(app: &mut PhotocraftApp, at: Point, off_paths: bool) {
    let pressed = app.ui.direct_selection.pressed.take();
    // The Pen path being drawn belongs to the layer it began on.
    if app.ui.tool != Tool::DirectSelection || app.ui.pen.is_some() {
        return;
    }
    let at = [at.x, at.y];
    let id = match pressed {
        Some(PathRef::Layer(id)) => Some(photocraft_doc::LayerId(id)),
        // The overlay takes the clicks near an outline, so this one has to be inside the shape, not in a hole of it.
        None if off_paths => crate::vector_ui::path_selection_pick(app, at, 0.0).filter(|id| {
            let r = PathRef::Layer(id.0);
            super::path_of(app, &r).is_some_and(|path| crate::path_components::lands_on(r, &path, at, 0.0))
        }),
        _ => None,
    };
    let (Some(id), Some(st)) = (id, app.session.active()) else { return };
    let offered = app.ui.tool_options.path_select_all_layers || st.is_layer_selected(id);
    if st.active_layer == Some(id) || !offered || !super::writable(app, &PathRef::Layer(id.0)) {
        return;
    }
    let in_target = pressed.is_none() && crate::path_components::on_target(app, at, 0.0);
    let selection = std::mem::take(&mut app.ui.direct_selection);
    let kept = super::still_valid(app, &selection);
    // The shape's path takes over from a path picked in the Paths panel, unless the click is inside both.
    if !in_target {
        app.ui.selected_path = None;
        app.ui.selected_path_saved = false;
    }
    crate::vector_ui::select_picked_layer(app, id);
    if kept {
        app.ui.direct_selection = DirectSelection { owner: Owner::current(app), ..selection };
    }
}

/// A pass over the canvas of `doc` that shows no editing overlay: a gesture begun on `doc` has nobody
/// to end it. A gesture on another document (a tiled pane whose paths are hidden) keeps going.
pub(crate) fn not_shown(app: &mut PhotocraftApp, doc: photocraft_doc::DocId) {
    if app.ui.direct_selection.editing.as_ref().is_none_or(|owner| owner.document == doc) {
        app.ui.direct_selection.editing = None;
    }
    // Nor does a press on an anchor get its release once the active document shows no overlay.
    if app.session.active().is_some_and(|st| st.doc.id == doc) {
        app.ui.direct_selection.pressed_anchor = None;
    }
}

/// The overlay's own ⌫ / Delete with the Curvature Pen: the selected anchors go one by one, but with every anchor of
/// the path selected the path goes as a whole (the last anchor of a path is refused, which would leave a one-anchor
/// path and an error). A shape layer goes by its own ID: never the other selected layers, a targeted mask or a pixel
/// selection's Clear, which the generic Delete key would pick instead.
fn curvature_delete(app: &mut PhotocraftApp, path: PathRef, anchors: &[[usize; 2]]) {
    use crate::vector_ui::CurvatureDelete;
    match crate::vector_ui::curvature_delete_of(app, path, anchors) {
        CurvatureDelete::Anchors(path, anchors) => delete_anchors(app, path, &anchors, true),
        CurvatureDelete::Command(command, params) => {
            if let Err(e) = app.run(command, params) {
                fail(app, e);
            }
        }
        CurvatureDelete::Whole(PathRef::Work) => {
            if let Err(e) = app.run("path.delete", json!({"name": "work"})) {
                fail(app, e);
            }
        }
        // The active shape layer whose path this is, in one step.
        CurvatureDelete::Whole(PathRef::Layer(id)) => {
            if let Err(e) = app.run("layer.delete", json!({"layer": id})) {
                fail(app, e);
            }
        }
        // `curvature_delete_of` makes no other path whole.
        CurvatureDelete::Whole(_) => {}
        CurvatureDelete::Refused(why) => fail(app, why.into()),
    }
}

/// Deletes anchors `[subpath, knot]` of `path`, highest index first so the lower ones stay valid.
/// A live shape asks first (`live_shape_prompt`); the selection then keeps only the path, or what `rest_of_subpaths` selects.
pub(crate) fn delete_anchors(app: &mut PhotocraftApp, path: PathRef, anchors: &[[usize; 2]], segments: bool) {
    let mut order = anchors.to_vec();
    order.sort_unstable_by(|a, b| b.cmp(a));
    if order.is_empty() || refused(app, path) {
        return;
    }
    if path == PathRef::Pen {
        edit_draft(app, false, |draft| {
            let Some(sub) = draft.subpaths.get_mut(0) else { return false };
            order.iter().filter(|[s, _]| *s == 0).fold(false, |changed, [_, k]| sub.remove_knot(*k) || changed)
        });
        app.ui.direct_selection = DirectSelection { target: Some(path), ..Default::default() };
        return;
    }
    let first = anchor_params(app, path, segments, &order[0]);
    if crate::dialogs::live_shape_prompt::ask(app, path, &first) {
        return;
    }
    if let Err(error) = delete_in_order(app, path, order, segments) {
        fail(app, error);
    }
}

/// The live-shape question's Yes for ⌫ / Delete (`first` is the deletion it asked about): every selected anchor of
/// `path` goes, as on a path that needs no question. `None` when `first` is not one of several selected anchors;
/// else the deletion's outcome, an `Err` when the engine refused it (some anchors may be gone by then).
pub(crate) fn delete_selected_after_question(app: &mut PhotocraftApp, path: PathRef, first: &Value) -> Option<Result<(), String>> {
    let ds = &app.ui.direct_selection;
    let mut order = ds.anchors.clone();
    order.sort_unstable_by(|a, b| b.cmp(a));
    let asked = order.first().is_some_and(|[s, k]| first.get("subpath") == Some(&json!(s)) && first.get("knot") == Some(&json!(k)));
    if first.get("segments") != Some(&json!(true)) || order.len() < 2 || !asked || ds.target != Some(path) || !super::still_valid(app, ds) {
        return None;
    }
    Some(delete_in_order(app, path, order, true))
}

/// Deletes `order`, anchors of `path` sorted highest first, in one History step. The first refusal stops it and is the
/// `Err`; the anchors deleted before it stay deleted.
fn delete_in_order(app: &mut PhotocraftApp, path: PathRef, mut order: Vec<[usize; 2]>, segments: bool) -> Result<(), String> {
    // A subpath with every anchor selected goes in one command: one per anchor takes minutes on a traced path.
    let whole = if segments { take_whole_subpaths(app, path, &mut order) } else { Vec::new() };
    // The Curvature Pen's delete joins the neighbours instead, so it renumbers nothing (#33124).
    if segments && app.ui.tool != Tool::CurvaturePen {
        follow_opened_subpaths(app, path, &mut order);
    }
    let key = (order.len() > 1).then(|| format!("delete-anchor-{}", app.ui.alloc_id()));
    // A Delete Anchor click on a saved path selects the anchor that followed the deleted one and shows only its
    // subpath's anchors (#12769).
    let follower = (app.ui.tool == Tool::DeleteAnchorPoint && matches!(path, PathRef::Saved(_)) && order.len() == 1)
        .then(|| super::path_of(app, &path).map(|before| before.subpaths.len()))
        .flatten();
    let mut counts = vec![subpath_count(app, path)];
    let mut deleted = false;
    let mut refused = None;
    for anchor in &order {
        let mut params = anchor_params(app, path, segments, anchor);
        if whole.contains(&anchor[0]) {
            params["whole"] = json!(true);
        }
        if let Some(key) = &key {
            params["coalesce"] = json!(key);
        }
        match app.run("path.deleteAnchor", params) {
            Ok(_) => {
                deleted = true;
                counts.push(subpath_count(app, path));
            }
            Err(e) => {
                refused = Some(e);
                break;
            }
        }
    }
    // The anchors shift: a selection on this path would point at the wrong ones.
    if deleted {
        let after = follower.and_then(|before| {
            let [subpath, knot] = order[0];
            let current = super::path_of(app, &path)?;
            let edit = crate::vector_ui::edit_path(&current, path.key());
            Some(PathSelection::after_delete(&edit, KnotRef::new(subpath, knot), before))
        });
        app.ui.direct_selection = match after {
            Some(selection) => DirectSelection {
                target: Some(path),
                anchors: selection.anchors.iter().map(|k| [k.subpath, k.knot]).collect(),
                shown: selection.shown,
                owner: Owner::current(app),
                after_delete: true,
                ..Default::default()
            },
            None => segments
                .then(|| rest_of_subpaths(app, path, &order, &counts, refused.is_some()))
                .flatten()
                .unwrap_or_else(|| DirectSelection { target: Some(path), ..Default::default() }),
        };
    }
    refused.map_or(Ok(()), Err)
}

/// The subpaths `order` (highest first) holds every anchor of; it keeps only the first anchor of each.
fn take_whole_subpaths(app: &PhotocraftApp, path: PathRef, order: &mut Vec<[usize; 2]>) -> Vec<usize> {
    let Some(current) = super::path_of(app, &path) else { return Vec::new() };
    let count = |subpath: usize| current.subpaths.get(subpath).map_or(0, |sub| sub.knots.len());
    let whole: Vec<usize> = order
        .chunk_by(|a, b| a[0] == b[0])
        .filter(|anchors| anchors.iter().rev().map(|[_, k]| *k).eq(0..count(anchors[0][0])))
        .map(|anchors| anchors[0][0])
        .collect();
    order.retain(|[s, k]| *k == 0 || !whole.contains(s));
    whole
}

/// ⌫ / Delete on the selected segment: `path.deleteSegment` with `params`. With Direct Selection the anchors left of its
/// subpath are selected then ([`rest_of_subpaths`]), so the next Delete removes these and not the whole path (#33483).
pub(crate) fn delete_segment(app: &mut PhotocraftApp, params: Value) {
    let selected = app.ui.direct_selection.target.zip(app.ui.direct_selection.segment);
    if selected.is_some_and(|(path, _)| refused(app, path)) {
        return;
    }
    let before = selected.map_or(0, |(path, _)| subpath_count(app, path));
    if let Err(e) = app.run("path.deleteSegment", params) {
        fail(app, e);
        return;
    }
    if let Some((path, segment)) = selected.filter(|_| app.ui.tool == Tool::DirectSelection) {
        let counts = [before, subpath_count(app, path)];
        app.ui.direct_selection =
            rest_of_subpaths(app, path, &[segment], &counts, false).unwrap_or_else(|| DirectSelection { target: Some(path), ..Default::default() });
    }
}

/// A closed subpath that loses an anchor with its segments opens there and starts at the next anchor, which renumbers
/// the others (#27026): the rest of `order` (highest first) in that subpath gets the indices they have by then. The
/// subpath is open from then on, so the later deletions, still highest first, renumber nothing that is left.
fn follow_opened_subpaths(app: &PhotocraftApp, path: PathRef, order: &mut [[usize; 2]]) {
    let Some(before) = super::path_of(app, &path) else { return };
    for anchors in order.chunk_by_mut(|a, b| a[0] == b[0]) {
        let Some(([subpath, opened], rest)) = anchors.split_first_mut() else { continue };
        let Some(sub) = before.subpaths.get(*subpath).filter(|sub| sub.closed) else { continue };
        let moved_to_front = sub.knots.len().saturating_sub(opened.saturating_add(1));
        for [_, knot] in rest {
            *knot = knot.saturating_add(moved_to_front);
        }
    }
}

/// A Delete Anchor click on empty canvas hides the anchors of the selected saved path (#12769) or the active shape
/// layer (#33484): its outline stays and it stays targeted.
fn hide_anchors(app: &mut PhotocraftApp) {
    if let Some((index, _)) = crate::vector_ui::selected_saved_path_index(app) {
        let owner = Owner::current(app);
        app.ui.direct_selection = DirectSelection { target: Some(PathRef::Saved(index)), shown: Some(Vec::new()), owner, ..Default::default() };
    } else if let Some(shape) = super::targeted_shape(app).filter(|(_, id)| !super::ignores(app, &PathRef::Layer(*id))) {
        if app.canvas_tools.vector.drawn_shape == Some(shape) {
            app.canvas_tools.vector.drawn_shape = None;
        }
        app.ui.direct_selection = DirectSelection::default();
    }
}

/// The tools measured with Delete pressed again after it removed an anchor (#33084).
fn repeats_delete(tool: Tool) -> bool {
    matches!(tool, Tool::AddAnchorPoint | Tool::DirectSelection)
}

fn subpath_count(app: &PhotocraftApp, path: PathRef) -> usize {
    super::path_of(app, &path).map_or(0, |path| path.subpaths.len())
}

fn anchor_count(app: &PhotocraftApp, path: PathRef) -> usize {
    super::path_of(app, &path).map_or(0, |path| path.subpaths.iter().map(|sub| sub.knots.len()).fold(0, usize::saturating_add))
}

/// The selection after ⌫ / Delete removed the first anchors of `order` from `path`, highest first; `counts` is the
/// number of subpaths before the first removal and after each one that went through. It is every anchor left in the
/// subpaths that lost one, in both halves of one that split, with only those shown, so the next Delete removes the
/// rest of them (#33084). When the engine `refused` the anchor after those, its subpath is selected too, also when
/// they are all that is left of a path that can't be emptied: the refusal is why they are still there. `None` with
/// another tool, when `counts` does not fit `order`, when nothing of these subpaths is left, and, with no refusal,
/// when they are all that is left of a path that can't be emptied (only a saved path can).
fn rest_of_subpaths(app: &PhotocraftApp, path: PathRef, order: &[[usize; 2]], counts: &[usize], refused: bool) -> Option<DirectSelection> {
    let done = counts.len().saturating_sub(1);
    if !repeats_delete(app.ui.tool) || (!refused && done != order.len()) || (refused && done >= order.len()) {
        return None;
    }
    let deleted = order.get(..done)?;
    // How many subpaths each one that lost an anchor is now: none, itself or its halves.
    let mut parts = std::collections::BTreeMap::new();
    for ([subpath, _], count) in deleted.iter().zip(counts.windows(2)) {
        let &[before, after] = count else { continue };
        let now = parts.entry(*subpath).or_insert(1usize);
        *now = now.saturating_add(after).saturating_sub(before);
    }
    // The refused anchor's subpath is one of those left, and has the highest index of what is still to go.
    if refused && let Some([subpath, _]) = order.get(done) {
        parts.entry(*subpath).or_insert(1usize);
    }
    let current = super::path_of(app, &path)?;
    let mut rest: Vec<usize> = Vec::new();
    let mut next = 0usize;
    for subpath in 0..*counts.first()? {
        let edited = parts.get(&subpath).copied();
        let end = next.saturating_add(edited.unwrap_or(1));
        if edited.is_some() {
            rest.extend(next..end);
        }
        next = end;
    }
    if !refused && rest.len() == current.subpaths.len() && !matches!(path, PathRef::Saved(_)) {
        return None;
    }
    let anchors: Vec<[usize; 2]> =
        rest.iter().filter_map(|s| Some((*s, current.subpaths.get(*s)?))).flat_map(|(s, sub)| (0..sub.knots.len()).map(move |k| [s, k])).collect();
    (!anchors.is_empty()).then(|| DirectSelection { target: Some(path), anchors, shown: Some(rest), owner: Owner::current(app), ..Default::default() })
}

/// A Convert Point press on empty canvas deselects the anchors and the segment; the path stays targeted (#33113).
fn deselect_anchors(app: &mut PhotocraftApp) {
    let ds = &mut app.ui.direct_selection;
    if ds.editing.is_none() && (!ds.anchors.is_empty() || ds.segment.is_some()) {
        ds.anchors.clear();
        ds.segment = None;
        app.nudge_bundle.reset();
    }
}

/// The path of `key` when this pass showed it.
fn known(key: u64, refs: &[PathRef]) -> Option<PathRef> {
    PathRef::from_key(key).filter(|r| refs.contains(r))
}

/// A Convert Point click on empty canvas hides the anchors of `target` (#12743): a saved path's as the first Escape
/// does, a shape layer's as they were before the tool drew them. Both outlast an undo and end with the tool. False for
/// any other path; `select` then stores a shape layer's selection with its anchors shown.
fn hide_convert_anchors(app: &mut PhotocraftApp, target: Option<PathRef>) -> bool {
    let escape_hidden = match target {
        Some(PathRef::Saved(index)) => Some(index),
        Some(PathRef::Layer(id)) if super::is_active_shape(app, id) => None,
        _ => return false,
    };
    app.canvas_tools.vector.convert_drawn_shape = None;
    let escape_tool = escape_hidden.map(|_| Tool::ConvertPoint);
    app.ui.direct_selection = DirectSelection { escape_hidden, escape_tool, ..Default::default() };
    true
}

/// Gives the keyboard back to the canvas: a focused anchor of the overlay takes Delete, also with nothing selected. The
/// focus is on the anchor's part, not on the overlay's own id.
fn surrender_focus(output: &BezierOutput) {
    output.edit.response.ctx.memory_mut(|memory| {
        if let Some(focused) = memory.focused() {
            memory.surrender_focus(focused);
        }
    });
}

/// The overlay's selection replaces this one and its owner; a running gesture stays. True when it hid the anchors
/// instead ([`hide_convert_anchors`]).
fn select(app: &mut PhotocraftApp, selection: &PathSelection) -> bool {
    let owner = Owner::current(app);
    let target = selection.path.and_then(PathRef::from_key);
    let anchors = ids(&selection.anchors);
    // Other anchors selected end a run of nudges (`nudge`), also when the first ones come back.
    if app.ui.direct_selection.target != target || app.ui.direct_selection.anchors != anchors {
        app.nudge_bundle.reset();
    }
    let mut shown = selection.shown.clone();
    if app.ui.tool == Tool::ConvertPoint && shown.as_ref().is_some_and(Vec::is_empty) {
        if hide_convert_anchors(app, target) {
            return true;
        }
        // A shape layer whose anchors cannot be hidden (several layers selected) keeps them drawn, so its next drag
        // converts as it did before the click.
        if matches!(target, Some(PathRef::Layer(_))) {
            shown = None;
        }
    }
    if super::owns(app.ui.tool)
        && let Some(PathRef::Layer(id)) = target
    {
        app.canvas_tools.vector.convert_drawn_shape = app.session.active().map(|st| (st.doc.id, id));
    }
    if let Some(PathRef::Layer(layer)) = target {
        super::mark_shape_drawn(app, layer);
    }
    let ds = &mut app.ui.direct_selection;
    let editing = ds.editing.take();
    let editing_mods = ds.editing_mods;
    let editing_overlay = ds.editing_overlay;
    let press_at = ds.press_at;
    let pressed = ds.pressed;
    *ds = DirectSelection {
        target,
        anchors,
        segment: selection.segment.map(|k| [k.subpath, k.knot]),
        shown,
        owner,
        editing,
        editing_mods,
        editing_overlay,
        press_at,
        pressed,
        ..Default::default()
    };
    false
}

fn side_name(side: HandleSide) -> &'static str {
    match side {
        HandleSide::In => "in",
        _ => "out",
    }
}

fn ids(anchors: &[KnotRef]) -> Vec<[usize; 2]> {
    anchors.iter().map(|k| [k.subpath, k.knot]).collect()
}

/// The Curvature Pen's click on an anchor of the Work Path or a saved path: the reference records it as "Drag Anchor
/// Point" though nothing moved (#12752). It goes in without `curvature`, so the curve is not solved again under a
/// click. A layer's path was not measured and an edit would end a live shape: nothing is recorded there.
fn curvature_click(app: &mut PhotocraftApp, refs: &[PathRef]) {
    let ds = &app.ui.direct_selection;
    let Some(r) = ds.target.filter(|r| refs.contains(r) && matches!(r, PathRef::Work | PathRef::Saved(_))) else { return };
    if ds.anchors.len() != 1 {
        return;
    }
    let params = json!({"anchors": ds.anchors, "move": [0.0, 0.0], "stepName": "Drag Anchor Point"});
    command(app, r, "path.moveAnchors", params);
}

/// Did a drag move at all? A click moves nothing and commits nothing.
fn moved(x: f64, y: f64) -> bool {
    x != 0.0 || y != 0.0
}

/// The knot `knot` of `r` as the document has it: before the edit being committed.
fn doc_knot(app: &PhotocraftApp, r: PathRef, knot: KnotRef) -> Option<photocraft_doc::Knot> {
    super::path_of(app, &r).and_then(|path| path.subpaths.get(knot.subpath)?.knots.get(knot.knot).copied())
}

/// The ⇧ Convert Point lock (#12739): the point `p` of `knot` on `r` moved onto a 45° step about
/// the anchor, which stands `shift` from where the document has it (Space moved it during the drag); `step` is the rule of the gesture measured — a handle-END drag takes the nearest
/// band ([`crate::stroke_constraint::handle_step_nearest_band`], whose (+60,+25) gives
/// (+60,+60)), a drag from the ANCHOR the step keeping the x component
/// ([`crate::stroke_constraint::handle_step_keep_x`], whose (+60,+25) gives (+60,0)). `None` when
/// the helper declines the lock (the unmeasured vertical band, a zero or non-finite offset) and
/// when the path, subpath or anchor is gone.
fn shift_lock(app: &PhotocraftApp, r: PathRef, knot: KnotRef, shift: Vec2, p: Point, step: fn(f64, f64) -> Option<[f64; 2]>) -> Option<Point> {
    let anchor = doc_knot(app, r, knot)?.anchor;
    let (ax, ay) = (anchor.x + shift.x, anchor.y + shift.y);
    let [dx, dy] = step(p.x - ax, p.y - ay)?;
    Some(Point::new(ax + dx, ay + dy))
}

/// Where the Convert Point tool's ⇧ handle-end drag lands (#12739). The overlay has already
/// turned `turned` to its own nearest 45° (craft-libs: on a diagonal the SHORTER offset on both
/// axes), which loses the pointer's x component the measured rows keep, so the lock starts again
/// from the handle as the pointer itself moved it: the handle's start plus `pointer_move`. Without
/// that move, or where the measured rule declines, the overlay's turn stands.
fn convert_handle_lock(app: &PhotocraftApp, r: PathRef, knot: KnotRef, side: HandleSide, turned: Point, pointer_move: Option<Vec2>) -> Point {
    let raw = pointer_move.and_then(|by| {
        let k = doc_knot(app, r, knot)?;
        let from = if matches!(side, HandleSide::In) { k.in_ctrl } else { k.out_ctrl };
        Some(Point::new(from.x + by.x, from.y + by.y))
    });
    raw.and_then(|raw| shift_lock(app, r, knot, Vec2::ZERO, raw, crate::stroke_constraint::handle_step_nearest_band)).unwrap_or(turned)
}

/// How the pass that ends an edit left the pointer, for the Convert Point ⇧ lock (#12739).
struct Release {
    /// ⇧ held at the gesture's end.
    shift: bool,
    /// The pointer's own move of the gesture, press to release, in document pixels, when both
    /// ends are known.
    pointer_move: Option<Vec2>,
    /// The selection of the anchors of the copy an ⌥ drag makes. A live-shape question that waits holds it, and its
    /// Yes selects it once the copy exists; No or a refused copy leave the selection as it was.
    copy: Option<DirectSelection>,
}

/// Runs the command a finished edit stands for. `dragged` is whether a pointer gesture made it:
/// an arrow-key nudge (`Set`) keeps the command's own step name, or is Direct Selection's
/// and the Add and Delete Anchor Point tools' "Nudge Path" (`nudge`), and takes no ⇧ handle lock. With ⇧ held at the gesture's end
/// (`release`) the Convert Point tool's drags take its handle lock (#12739); every other edit is
/// committed as it came. On a position-locked shape the Convert Point tool's edits run no command (#33383).
fn change_path(app: &mut PhotocraftApp, change: &PathEdit, refs: &[PathRef], tool: Tool, mods: Mods, dragged: bool, release: Release) {
    let Some(r) = known(change.path(), refs) else { return };
    if r == PathRef::Pen {
        // A drag of an anchor of the path being drawn (⌘/Ctrl with a pen tool, or the Direct Selection tool): the
        // anchor moves with its handles and the Curvature Pen takes the draft as the gesture left it, instead of
        // solving the curve again under the move (#12757). An arrow-key nudge of the draft, which is no pointer
        // gesture, and every other edit of it keep today's solve.
        let dragged_move = dragged && matches!(change, PathEdit::MoveAnchors { .. });
        edit_draft(app, dragged_move, |path| change.apply(path));
        return;
    }
    // A drag that ended where it began changes nothing, so there is nothing to refuse.
    let still = matches!(
        change,
        PathEdit::MoveAnchors { by, .. } | PathEdit::DuplicateSubpath { by, .. } | PathEdit::BendSegment { by, .. } if !moved(by.x, by.y)
    );
    if !still && refused(app, r) {
        return;
    }
    // The Convert Point tool names its steps as the reference does; the Pen's ⌥ and Direct
    // Selection (Convert Point with ⌘ too) keep the commands' own names. The same flag gates
    // the ⇧ handle lock: only the tool's own gestures take it, the ⌥/⌘-modifier versions of
    // those gestures were not measured and stay as they are (#12739).
    let convert_tool = tool == Tool::ConvertPoint && !mods.cmd;
    // The lock is a rule of the pointer gesture, so it needs `dragged`: an arrow-key nudge of a
    // handle reaches here as a `Set` with ⇧ held, and ⇧ there only picks the larger step
    // (craft-libs `NUDGE_FAR`). Locking that would cancel the nudge and still record a step.
    let lock = convert_tool && release.shift && dragged;
    // A shape with only its own position lock keeps its path (#33383). A drag is told why; a click is refused silently.
    if convert_tool && super::ignores(app, &r) {
        let pulled = dragged && !matches!(change, PathEdit::Convert { out: None, .. });
        if pulled && release.pointer_move.is_some_and(|by| moved(by.x, by.y)) {
            crate::dialogs::alerts::alert(app, tl!("Could not use the Convert Point tool because the layer is locked."));
        }
        return;
    }
    match change {
        // Right after a delete the arrow keys move nothing: nobody picked the anchor it selected (#33474).
        PathEdit::MoveAnchors { .. } | PathEdit::MoveHandle { .. } if !dragged && app.ui.direct_selection.after_delete => {}
        PathEdit::MoveAnchors { anchors, by, .. } if moved(by.x, by.y) => {
            let mut params = json!({"anchors": ids(anchors), "move": [by.x, by.y]});
            if convert_tool && !(dragged && anchors.len() == 1) {
                params["stepName"] = json!("Drag Path");
            } else if dragged && anchors.len() == 1 {
                // One anchor is "Drag Anchor Point" in History, two or more the command's
                // default "Drag Anchor Points", as in Photoshop (#13205).
                params["stepName"] = json!("Drag Anchor Point");
            } else if !dragged && matches!(tool, Tool::DirectSelection | Tool::AddAnchorPoint | Tool::DeleteAnchorPoint) {
                nudge(app, r, tool, &ids(anchors), params);
                return;
            }
            command_ask(app, r, tool, "path.moveAnchors", params);
        }
        // An ⌥ drag on a segment (#13211; Convert Point's too, #12742), or on an anchor with Add Anchor Point (#33085): a
        // copy of the subpath moves, the source stays. The reference names the two steps differently.
        PathEdit::DuplicateSubpath { subpath, by, grabbed, .. } => {
            let knots = super::path_of(app, &r).and_then(|path| path.subpaths.get(*subpath).map(|sub| sub.knots.len())).unwrap_or(0);
            let anchors: Vec<[usize; 2]> = (0..knots).map(|k| [*subpath, k]).collect();
            let step = if grabbed.is_some() { "Duplicate Paths" } else { "Drag Path" };
            let params = json!({"anchors": &anchors, "move": [by.x, by.y], "duplicate": true, "stepName": step});
            let copied = moved(by.x, by.y) && command_ask_selecting(app, r, tool, "path.moveAnchors", params, release.copy).is_some();
            // The overlay selected the copy and shows only its anchors: without one the source stays selected.
            // It chose so at the press, so ⌘ pressed since then does not matter here.
            if tool == Tool::ConvertPoint && !copied {
                app.ui.direct_selection.anchors = anchors;
                app.ui.direct_selection.shown = Some(vec![*subpath]);
            }
        }
        PathEdit::MoveCurvature { anchors, by, .. } if moved(by.x, by.y) => {
            let mut params = json!({"anchors": ids(anchors), "move": [by.x, by.y], "curvature": true});
            // An arrow-key nudge was not measured and keeps the command's own name (#12752).
            if dragged {
                params["stepName"] = json!("Drag Anchor Point");
            }
            command(app, r, "path.moveAnchors", params);
        }
        PathEdit::MoveHandle { knot, side, to, alone, .. } => {
            // The Convert Point tool's own drags and its ⌥ forms (Direct Selection ⌥, the Pen's ⌥ on a finished path), which move
            // the handle alone, take the lock (#16597); ⌘ with ⌥, the plain Direct Selection drag and the other tools' handle
            // drags (the Add Anchor Point tool's, whose ⌥ drag also moves a handle alone) were not measured.
            let alt_form = matches!(tool, Tool::DirectSelection | Tool::Pen) && *alone && !mods.cmd;
            let handle_lock = lock || (alt_form && release.shift && dragged);
            let to = if handle_lock { convert_handle_lock(app, r, *knot, *side, *to, release.pointer_move) } else { *to };
            let mut params = json!({"subpath": knot.subpath, "knot": knot.knot, "handle": side_name(*side), "to": [to.x, to.y], "independent": alone});
            if convert_tool && *alone {
                params["stepName"] = json!("Corner Drag");
            }
            command_ask(app, r, tool, "path.moveHandle", params);
        }
        PathEdit::BendSegment { segment, t, by, constrain, .. } if moved(by.x, by.y) => {
            let params = json!({"subpath": segment.subpath, "knot": segment.knot, "t": t, "move": [by.x, by.y], "constrain": constrain});
            command_ask(app, r, tool, "path.bendSegment", params);
        }
        PathEdit::Convert { knot, by, out, .. } => {
            let mut params = json!({"subpath": knot.subpath, "knot": knot.knot});
            // Space held during the drag: the anchor moved with its handles, and `out` already includes that move.
            if moved(by.x, by.y) {
                params["move"] = json!([by.x, by.y]);
            }
            if let Some(out) = out {
                let out = if lock { shift_lock(app, r, *knot, *by, *out, crate::stroke_constraint::handle_step_keep_x).unwrap_or(*out) } else { *out };
                params["out"] = json!([out.x, out.y]);
            }
            // ⌥ held at the press on a corner: only the out handle is pulled out, as the preview shows it (#12740).
            if matches!(change, PathEdit::Convert { alone: true, .. }) {
                params["independent"] = json!(true);
            }
            if convert_tool {
                params["stepName"] = json!("Change Anchor Point");
            }
            command(app, r, "path.convertPoint", params);
        }
        PathEdit::ToggleCurvature { knot, .. } => {
            command(app, r, "path.convertPoint", json!({"subpath": knot.subpath, "knot": knot.knot, "curvature": true}));
        }
        PathEdit::InsertCurvature { segment, t, by, .. } => {
            add_and_move(app, r, "curvature-add", *segment, t.clamp(0.01, 0.99), [by.x, by.y], true);
        }
        // A hit right at a segment's end is an anchor (anchors win the hit test), so `t` is inside.
        PathEdit::InsertAnchor { segment, t, by, .. } => add_and_move(app, r, "add-anchor", *segment, *t, [by.x, by.y], false),
        // Add Anchor Point's drag: the new smooth anchor with its handles pulled out, as the Pen does (#12707).
        PathEdit::PullAnchor { segment, t, by, out, in_ctrl, .. } => add_and_pull(app, r, *segment, *t, [by.x, by.y], *out, *in_ctrl),
        _ => {}
    }
}

/// `path.addAnchor` on the segment leaving `segment`, the new anchor (`knot + 1`) moved by `by` (Space held during the
/// drag), then its out handle at `out` with the in handle opposite it (a smooth knot), or at `in_ctrl` once ⌥ broke the
/// pair; one history step.
fn add_and_pull(
    app: &mut PhotocraftApp,
    r: PathRef,
    segment: KnotRef,
    t: f64,
    by: [f64; 2],
    out: craft::behavior::kurbo::Point,
    in_ctrl: Option<craft::behavior::kurbo::Point>,
) {
    let key = format!("add-anchor-{}", app.ui.alloc_id());
    let add = json!({"subpath": segment.subpath, "knot": segment.knot, "t": t, "coalesce": key});
    if command(app, r, "path.addAnchor", add).is_none() {
        return;
    }
    // Before the handles: the in handle mirrors `out` through the moved anchor.
    if moved(by[0], by[1]) {
        let mv = json!({"anchors": [[segment.subpath, segment.knot + 1]], "move": by, "coalesce": key});
        if command(app, r, "path.moveAnchors", mv).is_none() {
            return;
        }
    }
    let at = json!({"subpath": segment.subpath, "knot": segment.knot + 1});
    let mut convert = at.clone();
    convert["out"] = json!([out.x, out.y]);
    convert["coalesce"] = json!(key);
    if command(app, r, "path.convertPoint", convert).is_none() {
        return;
    }
    if let Some(to) = in_ctrl {
        let mut handle = at;
        handle["handle"] = json!("in");
        handle["to"] = json!([to.x, to.y]);
        handle["independent"] = json!(true);
        handle["coalesce"] = json!(key);
        command(app, r, "path.moveHandle", handle);
    }
}

/// `path.addAnchor` on the segment leaving `segment`, then the drag's move of the new anchor
/// (`knot + 1`); one history step when both run.
fn add_and_move(app: &mut PhotocraftApp, r: PathRef, prefix: &str, segment: KnotRef, t: f64, by: [f64; 2], curvature: bool) {
    let dragged = moved(by[0], by[1]);
    let key = dragged.then(|| format!("{prefix}-{}", app.ui.alloc_id()));
    let mut add = json!({"subpath": segment.subpath, "knot": segment.knot, "t": t});
    if let Some(key) = &key {
        add["coalesce"] = json!(key);
    }
    if command(app, r, "path.addAnchor", add).is_none() || !dragged {
        return;
    }
    let mut mv = json!({"anchors": [[segment.subpath, segment.knot + 1]], "move": by, "coalesce": key});
    if curvature {
        mv["curvature"] = json!(true);
    }
    command(app, r, "path.moveAnchors", mv);
}

/// The Insert key: an anchor in the middle of the segment leaving `knot`.
fn insert(app: &mut PhotocraftApp, r: PathRef, knot: KnotRef, t: f64) {
    if refused(app, r) {
        return;
    }
    if r == PathRef::Pen {
        edit_draft(app, false, |path| path.subpaths.get_mut(knot.subpath).and_then(|sub| sub.insert_at(knot.knot, t)).is_some());
        return;
    }
    command(app, r, "path.addAnchor", json!({"subpath": knot.subpath, "knot": knot.knot, "t": t}));
}

/// A secondary click on a path part opens the canvas tool menu with that part as its point entry.
fn context(app: &mut PhotocraftApp, hit: &BezierHit, at: Pos2, tool: Tool, mods: Mods) {
    let Some(r) = PathRef::from_key(hit.path()) else { return };
    open_menu(app, at, tool, mods, Some((r, *hit)));
}

/// Opens the canvas tool menu at screen point `at`; on empty canvas (no `point`) it has no point entry (#25563).
fn open_menu(app: &mut PhotocraftApp, at: Pos2, tool: Tool, mods: Mods, point: Option<(PathRef, BezierHit)>) {
    let Some(doc) = crate::canvas::document_display::doc_point_at(app, at) else { return };
    crate::canvas_tool_menu::open_at(app, tool, mods, at, [doc.x, doc.y], point);
}

/// The `path.deleteAnchor` parameters for one anchor of `path`.
fn anchor_params(app: &PhotocraftApp, path: PathRef, segments: bool, &[s, k]: &[usize; 2]) -> Value {
    let mut params = json!({"subpath": s, "knot": k});
    if segments {
        params["segments"] = json!(true);
        // The Curvature Pen's curve closes up over the deleted anchor instead of opening there (#33124).
        if app.ui.tool == Tool::CurvaturePen {
            params["curvature"] = json!(true);
        }
    }
    with_target(app, path, params)
}

fn with_target(app: &PhotocraftApp, r: PathRef, mut params: Value) -> Value {
    if let (Some(p), Some(t)) = (params.as_object_mut(), r.params(app).as_object()) {
        p.extend(t.clone());
    }
    params
}

/// Direct Selection leaves a shape with only its own position lock set as it is (#33485): true, with the reason in the
/// status bar, when an edit of `r` must not run. Its anchors can still be selected.
pub(crate) fn refused(app: &mut PhotocraftApp, r: PathRef) -> bool {
    let refused = app.ui.tool == Tool::DirectSelection && super::ignores(app, &r);
    if refused {
        fail(app, tl!("Could not use the Direct Selection tool because the layer is locked.").into());
    }
    refused
}

fn fail(app: &mut PhotocraftApp, error: String) {
    app.ui.status = error;
    app.ui.status_error = true;
}

/// `command`, but a Direct Selection edit of a live shape asks first (#13216): while the live-shape
/// question waits, nothing runs; its Yes runs this command with these params
/// (`dialogs::live_shape_prompt`).
fn command_ask(app: &mut PhotocraftApp, r: PathRef, tool: Tool, id: &'static str, params: Value) -> Option<Value> {
    command_ask_selecting(app, r, tool, id, params, None)
}

/// [`command_ask`] for an edit that adds anchors: `select` is the selection of the new ones. A question that waits
/// keeps it, and its Yes selects it after the command ran.
fn command_ask_selecting(app: &mut PhotocraftApp, r: PathRef, tool: Tool, id: &'static str, params: Value, select: Option<DirectSelection>) -> Option<Value> {
    if tool == Tool::DirectSelection && crate::dialogs::live_shape_prompt::ask_edit(app, r, id, &params, select) {
        return None;
    }
    command(app, r, id, params)
}

/// Direct Selection's and the Add and Delete Anchor Point tools' arrow-key nudge of `anchors` (#13204): a "Nudge Path" step, and a run of
/// nudges of the same anchors is that one step, as the Move tool's nudges are (`nudge_bundle`).
/// A pause, another anchor selection or any other edit in between starts a new step.
fn nudge(app: &mut PhotocraftApp, r: PathRef, tool: Tool, anchors: &[[usize; 2]], mut params: Value) {
    params["stepName"] = json!("Nudge Path");
    let (Some(pause), Some(st)) = (crate::nudge_bundle::pause(app), app.session.active()) else {
        app.nudge_bundle.reset();
        command_ask(app, r, tool, "path.moveAnchors", params);
        return;
    };
    let what = format!("anchors:{r:?}:{anchors:?}");
    let run = app.nudge_bundle.join(&what, Seen::of(st), pause);
    params["coalesce"] = json!(format!("nudge:{run}"));
    let done = command_ask(app, r, tool, "path.moveAnchors", params).is_some();
    match app.session.active().filter(|_| done) {
        Some(st) => app.nudge_bundle.record(run, &what, Seen::of(st)),
        None => app.nudge_bundle.reset(),
    }
}

/// Whether ⌘/Ctrl held over a component of the path with no button down lent Path Selection to Direct Selection in the
/// pane under the pointer (`VectorTools::hover_lent`). The overlay then showed no parts, so the anchor that had the
/// keyboard focus lost it, and the keys it took (⌘A, ⌘ arrows) would fall to the app's own.
fn hover_lent(app: &PhotocraftApp) -> bool {
    app.ui.tool == Tool::DirectSelection && app.canvas_tools.vector.hover_lent.is_some()
}

/// ⌘A under [`hover_lent`], as the overlay's: every anchor of the path the selected anchors are on is selected, and the
/// canvas's pixels are not. `false` with no anchor selected on an editable path, or when the lend does not hold.
pub(crate) fn lent_select_all(app: &mut PhotocraftApp) -> bool {
    if !hover_lent(app) {
        return false;
    }
    let Some((_, path, _)) = crate::path_components::selected(app) else { return false };
    let anchors: Vec<[usize; 2]> = path.subpaths.iter().enumerate().flat_map(|(s, sub)| (0..sub.knots.len()).map(move |k| [s, k])).collect();
    if app.ui.direct_selection.anchors != anchors {
        app.nudge_bundle.reset();
    }
    let ds = &mut app.ui.direct_selection;
    if let Some(shown) = &mut ds.shown {
        for [subpath, _] in &anchors {
            if !shown.contains(subpath) {
                shown.push(*subpath);
            }
        }
    }
    ds.anchors = anchors;
    ds.segment = None;
    true
}

/// A ⌘ arrow reaching Path Selection's pass while Direct Selection is the tool, so with no press running (that pass is
/// the lent hover, [`hover_lent`]; the tool host holds the tools' state then, so the flag is not readable). As the
/// overlay's: the selected anchors move 1 document unit along the arrow as the lending canvas shows it, one "Nudge
/// Path" step for a run of them. `direction` is the arrow's direction in document space (its screen vector taken
/// through that canvas's view, so a rotated, flipped or stretched view is followed), of any length: it is normalized
/// and not rounded. `now` is the egui time of the press. `false` with no anchor selected on an editable path, with a
/// zero or non-finite `direction`, with ⇧ or ⌥ held (they were not lent) or during a transform or text edit. On a shape
/// with only its position lock set it moves nothing and is `true` with the reason in the status bar ([`refused`]).
pub(crate) fn lent_nudge(app: &mut PhotocraftApp, direction: [f64; 2], mods: Mods, now: f64) -> bool {
    if app.ui.tool != Tool::DirectSelection || app.ui.transform.is_some() || app.ui.text_edit.is_some() || !mods.cmd || mods.shift || mods.alt || mods.ctrl {
        return false;
    }
    let length = direction[0].hypot(direction[1]);
    if !length.is_finite() || length <= 0.0 {
        return false;
    }
    let by = direction.map(|v| v / length);
    if by.iter().any(|v| !v.is_finite()) {
        return false;
    }
    let Some((r, _, _)) = crate::path_components::selected(app) else { return false };
    // The overlay's own nudge refuses a position-locked shape (#33485): the key is taken, and the status says why.
    if refused(app, r) {
        return true;
    }
    app.nudge_bundle.now = now;
    let anchors = app.ui.direct_selection.anchors.clone();
    nudge(app, r, Tool::DirectSelection, &anchors, json!({"anchors": anchors, "move": by}));
    true
}

/// Runs `id` on `r`. The selection stays off the live UI while its own command runs (`sync_views`
/// checks ownership then) and is bound to the revision the command made.
pub(crate) fn command(app: &mut PhotocraftApp, r: PathRef, id: &str, params: Value) -> Option<Value> {
    let params = with_target(app, r, params);
    let mut selection = std::mem::take(&mut app.ui.direct_selection);
    match app.run(id, params) {
        Ok(v) => {
            selection.after_delete = false;
            keep_after_command(app, selection);
            Some(v)
        }
        Err(e) => {
            if selection.owner.as_ref().is_some_and(|owner| owner.valid(app)) {
                app.ui.direct_selection = selection;
            }
            fail(app, e);
            None
        }
    }
}

/// Edits the pen draft as a path of its own key and hands the result back to the pen. `moved` is the ⌘/Ctrl-drag
/// of an anchor: the Pen takes the draft as the gesture left it, and a Curvature Pen draft is not solved again
/// under it (#12757). Every other edit of the draft keeps the solve.
fn edit_draft(app: &mut PhotocraftApp, moved: bool, edit: impl FnOnce(&mut EditPath) -> bool) {
    let Some(draft) = app.ui.pen.as_ref().map(|pen| pen.draft.clone()) else { return };
    let mut path = EditPath::new(PathRef::Pen.key(), vec![draft]).copies(false);
    if !edit(&mut path) {
        return;
    }
    if let Some(draft) = path.subpaths.into_iter().next() {
        if moved {
            crate::vector_ui::replace_draft_as_moved(app, &draft);
        } else {
            crate::vector_ui::replace_draft(app, &draft);
        }
    }
}

#[cfg(test)]
#[path = "../anchor_tools/add_anchor_alt_tests.rs"]
mod add_anchor_alt_tests;
#[cfg(test)]
#[path = "../anchor_tools/add_anchor_delete_key_tests.rs"]
mod add_anchor_delete_key_tests;
#[cfg(test)]
#[path = "../anchor_tools/add_anchor_drag_tests.rs"]
mod add_anchor_drag_tests;
#[cfg(test)]
#[path = "../anchor_tools/add_anchor_escape_tests.rs"]
mod add_anchor_escape_tests;
#[cfg(test)]
#[path = "../anchor_tools/add_anchor_lock_tests.rs"]
mod add_anchor_lock_tests;
#[cfg(test)]
#[path = "../anchor_tools/add_anchor_select_tests.rs"]
mod add_anchor_select_tests;
#[cfg(test)]
#[path = "../anchor_tools/add_anchor_targeted_path_tests.rs"]
mod add_anchor_targeted_path_tests;
#[cfg(test)]
#[path = "../anchor_tools/add_anchor_tolerance_tests.rs"]
mod add_anchor_tolerance_tests;
#[cfg(test)]
#[path = "../anchor_tools/delete_anchor_alt_tests.rs"]
mod delete_anchor_alt_tests;
#[cfg(test)]
#[path = "../anchor_tools/delete_anchor_delete_key_tests.rs"]
mod delete_anchor_delete_key_tests;
#[cfg(test)]
#[path = "../anchor_tools/delete_anchor_drag_segment_tests.rs"]
mod delete_anchor_drag_segment_tests;
#[cfg(test)]
#[path = "../anchor_tools/delete_anchor_enter_tests.rs"]
mod delete_anchor_enter_tests;
#[cfg(test)]
#[path = "../anchor_tools/delete_anchor_escape_tests.rs"]
mod delete_anchor_escape_tests;
#[cfg(test)]
#[path = "../anchor_tools/delete_anchor_live_shape_tests.rs"]
mod delete_anchor_live_shape_tests;
#[cfg(test)]
#[path = "../anchor_tools/delete_anchor_lock_tests.rs"]
mod delete_anchor_lock_tests;
#[cfg(test)]
#[path = "../anchor_tools/delete_anchor_targeted_path_tests.rs"]
pub(crate) mod delete_anchor_targeted_path_tests;
#[cfg(test)]
#[path = "../anchor_tools/tests.rs"]
mod tests;
