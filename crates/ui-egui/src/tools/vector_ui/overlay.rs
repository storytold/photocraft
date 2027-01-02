use craft::behavior::{Buttons, CanvasView, PointerButton};
use craft::draw::ui::EditSubpath;
use craft::draw::ui::pen::{AnchorsShown, BezierHit, BezierOutput, BezierOverlay, BezierTool, EditPath, HandlesShown, PathMode, PathSelection};
use craft::keymap::Mods;
use craft::ui::contract::{Bind, Show as _};
use photocraft_doc::vector::Path;
use photocraft_doc::{DocId, Document, LayerContent};

use super::path_ops::{MovedPath, active_type_path, edit_path, path_selection_preview, targeted_vector_mask, work_path_shown_in};
use crate::PhotocraftApp;
use crate::direct_select::PathRef;
use crate::state::Tool;

/// What a pass of [`show_paths`] reports: the overlay's output and the path each shown `EditPath`
/// stands for, in the order they were given. A report names a path by its key (`PathRef::key`);
/// map it back with `PathRef::from_key`, never by position.
pub(crate) struct BezierShown {
    /// What the overlay reported.
    pub output: BezierOutput,
    /// The `PathRef` of each `EditPath` shown, in order.
    pub refs: Vec<PathRef>,
}

/// Does `tool` draw the anchor squares of the paths it can edit? Path Selection does, and so do
/// the Pen tools: as in Photoshop, a path finished with Enter or by closing it keeps its anchors
/// on screen, so it can still be edited (⌘/Ctrl-drag, Auto Add/Delete) (#6884, #4716).
pub(crate) fn shows_anchors(tool: Tool) -> bool {
    // Add/Delete Anchor Point and Convert Point show the editing overlay instead.
    matches!(tool, Tool::PathSelection | Tool::Pen | Tool::FreeformPen | Tool::CurvaturePen)
}

#[cfg(test)]
/// The saved path selected in the Paths panel: Photoshop's target path, drawn on the canvas with
/// any tool (#6550). `None` when the panel selects the work path, a layer's path or nothing.
pub(crate) fn selected_saved_path(app: &PhotocraftApp) -> Option<&Path> {
    let sel = app.ui.selected_path.as_deref().filter(|s| *s != "work" && (*s != "layer" || crate::vector_ui::active_path_is_saved(app)))?;
    app.session.active()?.doc.paths.iter().find(|p| p.name == sel).map(|p| &p.path)
}

/// [`selected_saved_path`] with its index in the document's `paths`: the saved path Path
/// Selection and Direct Selection edit (#8478).
pub(crate) fn selected_saved_path_index(app: &PhotocraftApp) -> Option<(usize, Path)> {
    let sel = app.ui.selected_path.as_deref().filter(|s| *s != "work" && (*s != "layer" || crate::vector_ui::active_path_is_saved(app)))?;
    app.session.active()?.doc.paths.iter().enumerate().find(|(_, p)| p.name == sel).map(|(i, p)| (i, p.path.clone()))
}

/// View › Show › Target Path (under Extras) hides the paths; the Pen's path in progress stays.
/// Free Transform Path draws the path through its box instead (transform_tool).
pub(crate) fn paths_shown(app: &PhotocraftApp, doc: Option<photocraft_doc::DocId>) -> bool {
    app.ui.view.shows(app.document_show(doc).target_path) && app.ui.transform.as_ref().is_none_or(|t| t.path.is_none())
}

/// The overlay tool of the editing tools (Direct Selection, the anchor tools, the Pen with ⌘);
/// `None` for Path Selection, the Pen and the shape tools, whose paths are only shown.
fn editing_tool(app: &PhotocraftApp, mods: Mods, lent: bool) -> Option<BezierTool> {
    if lent {
        return None;
    }
    // PLAN: assumed `direct_select::path_tool(Tool, Mods)` (R21; tools-w39)
    let tool = crate::direct_select::path_tool(app.ui.tool, mods)?;
    let mode = PathMode::resolve(tool, mods, app.ui.pen.is_some(), app.ui.tool_options.pen_auto_add_delete);
    (!matches!(mode.bezier, BezierTool::Anchors)).then_some(mode.bezier)
}

/// The paths a non-editing tool shows in the canvas of `doc`: the Work Path when shown, the
/// selected saved path, the active shape layer's path (unless a click deselected it), a targeted vector mask, a type path, the
/// Path Selection drag's moved copy and the open Pen draft. The Paths-panel selection and the
/// targets belong to the active document. `anchors`: the tool draws the paths' anchor squares. The Path Selection `lent`
/// by another tool can move the Work Path, so it shows then too (#25464).
pub(super) fn shown_paths(app: &PhotocraftApp, doc: &Document, anchors: bool, lent: bool) -> Vec<(PathRef, EditPath)> {
    let active = app.session.active().is_some_and(|st| st.doc.id == doc.id);
    let mut out: Vec<(PathRef, EditPath)> = Vec::new();
    let mut add = |r: PathRef, p: &Path| out.push((r, edit_path(p, r.key())));
    if paths_shown(app, Some(doc.id)) {
        // A Path Selection drag shows its path where the release will put it.
        let moving = path_selection_preview(app, doc);
        let moved = |which: MovedPath| moving.as_ref().filter(|(m, _)| *m == which).map(|(_, p)| p);
        // The Work Path is drawn only while it is the path selected in the Paths panel or a path
        // tool is active, as in Photoshop: a Work Path left unselected (one a PSD arrived with,
        // or after Ctrl-click Load as Selection) would otherwise cover the marching ants (#6551).
        if let Some(wp) = doc.work_path.as_ref().filter(|_| work_path_shown_in(app, doc))
            && (anchors || lent || app.ui.selected_path.as_deref() == Some("work"))
        {
            add(PathRef::Work, moved(MovedPath::Work).unwrap_or(wp));
        }
        // The saved path selected in the Paths panel is the target path (#6550).
        if active && let Some((i, p)) = selected_saved_path_index(app) {
            add(PathRef::Saved(i), moved(MovedPath::Saved).unwrap_or(&p));
        }
        let st = app.session.documents().iter().find(|s| s.doc.id == doc.id);
        if let Some(l) = st.and_then(|s| s.active_layer.and_then(|id| s.doc.layer(id)))
            && let LayerContent::Shape(sh) = &l.content
        {
            // Hide the stale shape path while its transform preview is active.
            let transforming_this_shape =
                app.ui.transform.as_ref().is_some_and(|t| t.layer == l.id.0 && !t.selection && t.target.is_none() && t.path.is_none());
            // A click that deselected the path hides it; a drag from there still shows what it moves (#27735).
            let moved = moved(MovedPath::Shape(l.id.0));
            let unselected = active && moved.is_none() && crate::vector_ui::shape_path_unselected(app);
            if !transforming_this_shape && !unselected {
                add(PathRef::Layer(l.id.0), moved.unwrap_or(&sh.path));
            }
        }
        // An ⌥-drag of a shape that is not the active layer yet (Select: All Layers): its release selects it (#13280).
        if let Some((MovedPath::Shape(id), p)) = moving.as_ref()
            && st.and_then(|s| s.active_layer).is_none_or(|active| active.0 != *id)
        {
            add(PathRef::Layer(*id), p);
        }
        if active {
            // A targeted vector mask shows its path with any tool (#196).
            if let Some((id, p)) = targeted_vector_mask(app) {
                add(PathRef::Layer(id), moved(MovedPath::Mask(id)).unwrap_or(&p));
            }
            // So does type on a path's Type Path, which the Pen's Auto Add/Delete edits (#9114).
            if let Some((id, p)) = active_type_path(app) {
                add(PathRef::TypePath(id), &p);
            }
        }
    }
    // The Pen path in progress, only on the document it is drawn on: a view of another document never shows it (#5373).
    if let Some(pen) = app.ui.pen.as_ref().filter(|p| !p.draft.knots.is_empty()).filter(|_| app.ui.pen_doc.is_none_or(|d| d == doc.id)) {
        // The draft stands for the subpath it carries on, as in `direct_select::edit_paths`: a Curvature Pen's next anchor
        // bends the curve again, and the subpath's old outline would show beside it (#33131).
        if let Some((target, index)) = crate::direct_select::drafted_subpath(app)
            && let Some((_, path)) = {
                // A shape layer's own path and its targeted mask have the same ref, the mask last.
                let mut same = out.iter_mut().filter(|(r, _)| *r == target);
                let mask = pen.owner.as_ref().is_some_and(|o| matches!(o.target, super::PenTarget::VectorMask(_)));
                if mask { same.next_back() } else { same.next() }
            }
            && let Some(sub) = path.subpaths.get_mut(index)
        {
            *sub = EditSubpath::default();
        }
        out.push((PathRef::Pen, EditPath::new(PathRef::Pen.key(), vec![pen.draft.clone()]).copies(false)));
    }
    out
}

/// What [`show_paths`] shows for the canvas of `doc` with `mods` held: the overlay tool and each
/// path with its `PathRef` and whether its anchors show. The one builder of the overlay's paths. With `lent`
/// the tool stands as Path Selection (`VectorTools::path_selection_lent`), whose paths are only shown.
fn plan(app: &PhotocraftApp, doc: DocId, mods: Mods, lent: bool) -> (BezierTool, Vec<(PathRef, EditPath, AnchorsShown)>) {
    let Some(state) = app.session.documents().iter().find(|s| s.doc.id == doc) else { return (BezierTool::Anchors, Vec::new()) };
    let active = app.session.active().is_some_and(|st| st.doc.id == doc);
    if active
        && paths_shown(app, Some(doc))
        && let Some(bezier) = editing_tool(app, mods, lent)
    {
        let (paths, refs) = crate::direct_select::edit_paths(app, bezier);
        return (bezier, refs.into_iter().zip(paths).map(|(r, p)| (r, p, AnchorsShown::All)).collect());
    }
    let squares = shows_anchors(app.ui.tool) || (lent && !crate::vector_ui::is_shape_tool(app.ui.tool));
    let anchors = if squares { AnchorsShown::All } else { AnchorsShown::Hidden };
    (BezierTool::Anchors, shown_paths(app, &state.doc, squares, lent).into_iter().map(|(r, p)| (r, p, anchors)).collect())
}

/// The overlay of `doc` can hide one path's anchors through its selection while keeping its pointer targets. The
/// Freeform Pen's Escape hides the Work Path's anchors of the active document only: another document's canvas keeps
/// its own, though its Work Path has the same key. `front` is the path in front of the others, the Pen's open draft
/// aside.
fn overlay_selection(app: &PhotocraftApp, doc: DocId, tool: BezierTool, front: Option<PathRef>) -> PathSelection {
    let active = app.session.active().is_some_and(|st| st.doc.id == doc);
    if active && tool == BezierTool::Anchors && crate::direct_select::work_anchors_hidden(app) {
        return PathSelection::new(Some(PathRef::Work.key()), Vec::new(), None).shown(Some(Vec::new()));
    }
    let mut selection = crate::direct_select::selection(app, tool);
    if app.ui.tool != Tool::ConvertPoint || tool != BezierTool::Convert {
        return selection;
    }
    let Some(index) = crate::direct_select::escape_hidden_path(app) else {
        // Naming the path with nothing selected on it lets a click on empty canvas hide that path's anchors (#12743).
        return match front.filter(|_| selection.path.is_none()) {
            Some(path) => {
                let hidden = crate::direct_select::shape_anchors_undrawn(app, path);
                PathSelection::new(Some(path.key()), Vec::new(), None).shown(hidden.then(Vec::new))
            }
            None => selection,
        };
    };

    let saved = PathRef::Saved(index).key();
    // A fresh anchor selection takes precedence. A different path's segment uses the same
    // primary selection slot, so keep it when it is active.
    if selection.segment.is_some() || (selection.path == Some(saved) && !selection.anchors.is_empty()) {
        return selection;
    }
    let anchors = std::mem::take(&mut selection.anchors);
    if let Some(other) = selection.path.filter(|path| *path != saved)
        && !anchors.is_empty()
    {
        selection = selection.also(other, anchors);
    }
    selection.path = Some(saved);
    selection.shown(Some(Vec::new()))
}

/// Shows the paths of the canvas of `doc` as one `BezierOverlay` over `at` and returns
/// its report with the path of each `EditPath`. `None` when no path shows; the editing state is
/// then told so (`edits::not_shown`).
pub(crate) fn show_paths(app: &mut PhotocraftApp, ui: &mut egui::Ui, at: egui::Rect, doc: DocId, view: &CanvasView) -> Option<BezierShown> {
    let mods = craft::ui::runtime::pointer::mods(ui.ctx());
    let lent = app.canvas_tools.vector.path_selection_lent(app, ui.ctx());
    let (tool, shown) = plan(app, doc, mods, lent);
    if shown.is_empty() {
        crate::direct_select::edits::not_shown(app, doc);
        return None;
    }
    let anchors = shown.first().map_or(AnchorsShown::Hidden, |(_, _, a)| *a);
    let (refs, paths): (Vec<PathRef>, Vec<EditPath>) = shown.into_iter().map(|(r, p, _)| (r, p)).unzip();
    let selection = if app.ui.tool == Tool::Pen
        && tool == BezierTool::Direct
        && let Some((mut picked, endpoint)) = crate::direct_select::pen_draft_selection(app)
    {
        // The Pen draws the endpoint handles even when another anchor is picked.
        // Expose those handles to the pointer, but leave anchor clicks (including
        // Shift toggles) and keyboard edits to the real selection (#24011).
        let pointer = craft::ui::runtime::pointer::press_state(ui.ctx());
        // The pass that brings the release no longer holds the button, yet its release still ends the drag.
        let held = pointer.buttons.contains(Buttons::PRIMARY) || pointer.release == Some(PointerButton::Primary);
        let held_id = egui::Id::unique("pen-draft-handle-press");
        // Whether the primary button is held, or released in this pass, after a press that hit one of the
        // endpoint's handles. A key pressed during that drag, in the release pass too, must not take the
        // handle out of the overlay's layout, or the drag is lost.
        let mut on_handle = held && ui.ctx().data(|data| data.get_temp::<bool>(held_id)).unwrap_or(false);
        if !picked.anchors.contains(&endpoint) {
            if on_handle || !craft::ui::runtime::keys::keyed(ui.ctx()) {
                // The overlay must declare the handles on hover, before the press
                // that targets one, and keep them through the drag and release.
                picked.anchors.push(endpoint);
                if let Some(press) = pointer
                    .press
                    .filter(|p| p.button == PointerButton::Primary && crate::canvas::document_display::above_status(ui, view.rect).contains(p.origin))
                {
                    let reach = craft::ui::runtime::env::Env::root_hit_reach(ui.ctx());
                    let hit = BezierOverlay::hit_test(&paths, &picked, HandlesShown::default(), view, press.origin, reach);
                    on_handle = matches!(hit, Some(BezierHit::Handle { .. }));
                    if !on_handle {
                        picked.anchors.pop();
                    }
                }
            } else {
                on_handle = false;
            }
        } else {
            on_handle = false;
        }
        ui.ctx().data_mut(|data| data.insert_temp(held_id, on_handle && pointer.buttons.contains(Buttons::PRIMARY)));
        picked
    } else {
        overlay_selection(app, doc, tool, refs.iter().rev().copied().find(|r| *r != PathRef::Pen))
    };
    // Given, not bound: the paths come from the document each pass and only an edit's end (`Commit`, `Set`) changes
    // the document, so a drag's own updates are no outside change that cancels it.
    let base_paths = mods.shift.then(|| paths.clone());
    let slot = mods.shift.then(|| craft::ui::primitives::PaintSlot::reserve(ui.painter()));
    let overlay = BezierOverlay::new("Paths", Bind::given(paths), &selection)
        .tool(tool)
        .anchors(anchors)
        .path_options(&app.ui.tool_options.path_options)
        .constrain_path_dragging(app.ui.tool == Tool::DirectSelection && app.ui.tool_options.path_constrain_dragging);
    // The Pen's ⌥ gives the overlay Convert Point's tool too, but ⌥ on a segment is the tool's own (#12742).
    let overlay = overlay.alt_takes_subpath(app.ui.tool == Tool::ConvertPoint);
    let overlay = overlay.hidden_anchor_move(app.ui.tool == Tool::ConvertPoint);
    // Command temporarily edits with Direct Selection, but the selected tool still decides the cursor. A path being drawn
    // is told apart from a Type Path, which takes no copies either (#27211). A Freeform Pen trace left open at a tool
    // switch is not one the other tools are drawing.
    let tracing = app.ui.tool == Tool::FreeformPen && app.canvas_tools.vector.freeform.draft.is_open();
    let drawing = refs.contains(&PathRef::Pen) || tracing;
    let overlay = match crate::direct_select::path_tool(app.ui.tool, mods).filter(|_| !lent) {
        Some(source) => overlay.cursor_tool(source).drawing(drawing),
        None => overlay,
    };
    let output = overlay.show_at(ui, at);
    // The Convert Point ⇧ handle lock (#12739, #15881, #16597) constrains the drag differently from the
    // overlay's own preview: when it changes the edit in progress, replace the unconstrained paint with
    // the locked preview so the drawn handles sit where the release commits.
    if let (Some(slot), Some(mut preview_paths), Some(change)) = (slot, base_paths, &output.change) {
        let events = &output.edit.events;
        let began = events.iter().any(|e| matches!(e, craft::behavior::EditEvent::Begin { .. }));
        let dragged = !events.iter().any(|e| matches!(e, craft::behavior::EditEvent::Set { .. } | craft::behavior::EditEvent::Cancel { .. }))
            && (app.ui.direct_selection.editing.is_some() || began);
        let began_mods = if began { mods } else { app.ui.direct_selection.editing_mods };
        let frame = craft::ui::runtime::pointer::frame(ui.ctx());
        let press_at = frame
            .press
            .filter(|p| p.button == PointerButton::Primary && view.rect.contains(p.origin))
            .map(|p| view.to_doc(p.origin))
            .or(app.ui.direct_selection.press_at);
        let pointer_move = press_at.zip(frame.pick_pos.map(|p| view.to_doc(p))).map(|(press, now)| now - press);
        let lock = crate::direct_select::edits::ShiftLock { tool: app.ui.tool, began_mods, shift: mods.shift, dragged, pointer_move };
        if let Some(locked) = crate::direct_select::edits::locked_edit(app, change, &refs, lock) {
            let _ = locked.apply_all(&mut preview_paths);
            let _ = slot.take_after(ui.ctx());
            let preview_selection = output.select.as_ref().unwrap_or(&selection);
            let _ = BezierOverlay::display("Paths preview", &preview_paths, preview_selection)
                .anchors(anchors)
                .path_options(&app.ui.tool_options.path_options)
                .show_at(ui, at);
        }
    }
    Some(BezierShown { output, refs })
}

/// What [`show_paths`] would show in the canvas of `doc` with no modifier held, without a pass.
#[cfg(test)]
pub(crate) fn overlay_paths(app: &PhotocraftApp, doc: DocId) -> Vec<(PathRef, EditPath, AnchorsShown)> {
    overlay_paths_with(app, doc, Mods::default())
}

/// The selection [`show_paths`] gives `BezierOverlay::new` for the canvas of `doc` with no modifier held, without a pass.
#[cfg(test)]
pub(crate) fn overlay_selection_shown(app: &PhotocraftApp, doc: DocId) -> PathSelection {
    let mods = Mods::default();
    let (tool, paths) = plan(app, doc, mods, crate::direct_select::lends_path_selection(app.ui.tool, mods));
    overlay_selection(app, doc, tool, paths.iter().rev().map(|(r, ..)| *r).find(|r| *r != PathRef::Pen))
}

/// [`overlay_paths`] with `mods` held.
#[cfg(test)]
pub(crate) fn overlay_paths_with(app: &PhotocraftApp, doc: DocId, mods: Mods) -> Vec<(PathRef, EditPath, AnchorsShown)> {
    let (tool, mut paths) = plan(app, doc, mods, crate::direct_select::lends_path_selection(app.ui.tool, mods));
    let selection = overlay_selection(app, doc, tool, paths.iter().rev().map(|(r, ..)| *r).find(|r| *r != PathRef::Pen));
    for (_, path, anchors) in &mut paths {
        if !path.subpaths.is_empty() && (0..path.subpaths.len()).all(|subpath| !selection.shows(path.key, subpath)) {
            *anchors = AnchorsShown::Hidden;
        }
    }
    paths
}
