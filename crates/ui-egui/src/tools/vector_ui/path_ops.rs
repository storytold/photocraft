use super::overlay::selected_saved_path_index;
use super::paths_panel::{PathEntry, PathRow, path_rows};
use super::pen::pen_commit;
use super::{Affine, Document, LayerContent, Path, PhotocraftApp, Tool, Value, json};
use crate::direct_select::PathRef;
use craft::behavior::kurbo::Point as EditPoint;
use craft::draw::ui::pen::{EditPath, EditSubpath, Knot as EditKnot};
use craft::ui::runtime::env::{Label, UnitKind, Units};

/// The path that path commands act on without a name: the one selected in the Paths panel, else
/// the work path while it is shown (not after Make Selection hid it, #6079), else the selected
/// layer's shape path (unless a click deselected it, [`shape_path_unselected`]) or vector mask; `None` when there's none. A
/// work path or shape path that Escape put away with the current tool is skipped too (#12745).
pub fn active_path_name(app: &PhotocraftApp) -> Option<String> {
    if shape_path_unselected(app) {
        return None;
    }
    let st = app.session.active()?;
    let rows = path_rows(&st.doc, st.active_layer);
    let key = |r: &PathEntry| match r.kind {
        PathRow::Work => "work".to_string(),
        PathRow::Layer => "layer".to_string(),
        PathRow::Saved => r.name.clone(),
    };
    let selected = app.ui.selected_path.as_deref().filter(|s| rows.iter().any(|r| key(r) == *s)).map(str::to_string);
    let work = rows.iter().find(|r| r.kind == PathRow::Work).filter(|_| work_path_shown(app)).map(key);
    let layer = || rows.iter().find(|r| r.kind == PathRow::Layer).filter(|_| crate::direct_select::escape_put_away_shape(app).is_none()).map(key);
    selected.or(work).or_else(layer)
}

/// Is the active shape layer's own path not selected (#27735)? A Path Selection click on another layer's shape with
/// Select: Active Layers leaves the layer active, hides its path and greys the menu's path rows. It ends with a press on
/// the layer's own shape (not one that is cancelled), an edit of the document, or another mode, tool, layer selection or
/// target path.
pub(crate) fn shape_path_unselected(app: &PhotocraftApp) -> bool {
    app.ui.unselected_shape_path.as_ref().is_some_and(|owner| owner.valid(app))
        && !app.ui.tool_options.path_select_all_layers
        // Anchors that Ctrl's Direct Selection picked select their path.
        && app.ui.direct_selection.target.is_none()
        && app.session.active().is_some_and(|st| st.selected_layers().len() == 1)
}

/// Path Selection's press at `at`: one on the active layer's own shape selects its path again (a cancelled press puts
/// the deselected state back, [`PathSelectionEvent::Cancel`]). Whether a click there
/// deselects it ([`deselect_shape_path`]): on another layer's shape in the measured case only, with Select: Active
/// Layers, one selected layer, no other path targeted and no ⇧.
pub(super) fn press_shape_path(app: &mut PhotocraftApp, at: [f64; 2], tol: f64, shift: bool) -> bool {
    if crate::path_components::on_target(app, at, tol) || path_selection_pick(app, at, tol).is_some() {
        app.ui.unselected_shape_path = None;
        return false;
    }
    !shift
        && !app.ui.tool_options.path_select_all_layers
        && active_path_name(app).as_deref() == Some("layer")
        && !active_path_is_saved(app)
        && active_shape_path(app).is_some()
        && app.session.active().is_some_and(|st| st.selected_layers().len() == 1 && pick_shape_at(&st.doc, at, tol).is_some())
}

/// The click [`press_shape_path`] began deselects the active shape layer's path.
pub(super) fn deselect_shape_path(app: &mut PhotocraftApp) {
    app.ui.unselected_shape_path = crate::direct_select::Owner::current(app);
}

/// Is the active path a saved path called "layer", not the active layer's own path (#23869)? The selection is a
/// bare name, so the Paths panel records which of the two it picked; every other way to select "layer" clears that.
/// It must not ask [`active_path_name`]: that asks [`work_path_shown`], which comes back here (#12745).
pub fn active_path_is_saved(app: &PhotocraftApp) -> bool {
    app.ui.selected_path_saved
        && app.ui.selected_path.as_deref() == Some("layer")
        && app.session.active().is_some_and(|st| st.doc.paths.iter().any(|p| p.name == "layer"))
}

/// The commands that create a fill or adjustment layer and take a `"path"` as its vector mask.
pub fn takes_path_mask(id: &str) -> bool {
    id.starts_with("layer.newFillLayer.") || id.starts_with("layer.newAdjustmentLayer.")
}

/// The work or saved path explicitly selected in the Paths panel (not a layer's own path).
pub fn selected_document_path(app: &PhotocraftApp) -> Option<String> {
    let st = app.session.active()?;
    let sel = app.ui.selected_path.as_deref()?;
    // Asked on every frame for the menus, so it copies no path (`path_rows` does).
    let listed = (sel == "work" && st.doc.work_path.is_some()) || st.doc.paths.iter().any(|p| p.name == sel);
    listed.then(|| sel.to_string())
}

/// The params with which Layer › Vector Mask › Current Path names its path (#30657): the work or saved path selected
/// in the Paths panel, else the Work Path the Pen is drawing. `None` greys the entry. A layer's own path is none, also
/// when a saved path is called "layer" too.
pub(crate) fn current_path_params(app: &PhotocraftApp) -> Option<Value> {
    let selected = selected_document_path(app).and_then(|name| match name.as_str() {
        "layer" => app.ui.selected_path_saved.then(|| json!({"name": name, "saved": true})),
        _ => Some(json!({ "name": name })),
    });
    let drawn = || {
        let live = app.ui.pen.as_ref().is_some_and(|pen| pen.live_path && pen.owner.as_ref().is_some_and(|owner| owner.valid(app)));
        (live && app.session.active()?.doc.work_path.is_some()).then(|| json!({"name": "work"}))
    };
    selected.or_else(drawn)
}

/// The `params` of the command `id`: Current Path gets the path of [`current_path_params`], unless the caller names one
/// or gives a path; every other command keeps its own.
pub(crate) fn with_current_path(app: &PhotocraftApp, id: &str, params: Value) -> Value {
    if id != "layer.vectorMask.currentPath" || params.get("path").is_some() || params.get("name").is_some_and(|name| !name.is_null()) {
        return params;
    }
    let Some(Value::Object(named)) = current_path_params(app) else { return params };
    let mut all = match params {
        Value::Object(given) => given,
        Value::Null => serde_json::Map::new(),
        other => return other,
    };
    all.extend(named);
    Value::Object(all)
}

/// New fill and adjustment layers take the path selected in the Paths panel as their vector mask,
/// as in Photoshop (#1419): the command gets it as `"path"` unless the caller set one (`null`
/// opts out). Only an explicitly selected work or saved path counts; deselect it by clicking the
/// panel's empty area.
pub fn with_active_path(app: &PhotocraftApp, id: &str, params: Value) -> Value {
    if !takes_path_mask(id) || params.get("path").is_some() {
        return params;
    }
    let Some(sel) = selected_document_path(app) else { return params };
    match params {
        Value::Object(mut m) => {
            m.insert("path".into(), json!(sel));
            Value::Object(m)
        }
        _ => json!({ "path": sel }),
    }
}

/// ⌘↩ / Ctrl+Enter (#306): load a path as a selection, like Photoshop with a Pen or Path
/// Selection tool or a path selected in the Paths panel. A path being drawn with the Pen is
/// finished first and loads; otherwise [`active_path_name`]. `params` may set feather, mode…
/// A path of which only some `subpaths` were used stays targeted (#29267).
pub fn path_to_selection(app: &mut PhotocraftApp, params: Value) -> Result<Value, String> {
    if app.ui.pen.as_ref().is_some_and(|p| p.draft.knots.len() >= 2) {
        // The finished path becomes the work path, or a shape layer's path or a vector mask.
        if !pen_commit(app, false) {
            return Err(app.ui.status.clone());
        }
    }
    let name = active_path_name(app)
        .ok_or_else(|| tl!("No path to make a selection from: draw one with the Pen tool or select one in the Paths panel.").to_string())?;
    let mut p = params.as_object().cloned().unwrap_or_default();
    p.insert("name".into(), json!(name));
    if active_path_is_saved(app) {
        p.insert("saved".into(), json!(true));
    }
    let whole_path = p.get("subpaths").is_none_or(Value::is_null);
    let revision = app.session.active().map(|st| st.revision);
    let r = app.run("path.toSelection", Value::Object(p))?;
    crate::canvas_tool_menu::pen_dialogs::name_make_selection_step(app, revision);
    if whole_path {
        deselect_loaded_path(app, &name);
    }
    Ok(r)
}

/// The Pen options bar's Make Shape (Path mode, #10934): a new shape layer from the path being
/// drawn, or else from the Work Path or saved path that is the target path, with the shape tools'
/// fill and the Pen's own stroke, as one History step. A path being drawn is not committed: the shape takes what
/// the commit would have made (with a vector mask targeted, only the drawn path, and the mask
/// stays), see [`super::pen::make_shape_from_draft`]. A shape layer's own path or vector mask
/// isn't copied. The Work Path becomes the shape's path, so it is no longer selected in the Paths
/// panel. With a pen in an Indexed Color document it is refused with an alert and changes nothing
/// (#12840, #12910, #33443).
pub fn make_shape(app: &mut PhotocraftApp) -> Result<Value, String> {
    // Measured for the Pen (#12910) and the Curvature Pen (#33443): in an Indexed Color document the
    // reference application shows this alert with OK and changes nothing, so return before the draft is
    // touched or any command runs. The alert says "pen tool" for both; #12840 measures the Freeform Pen
    // with its own wording. The engine's `path.toShape` is left alone, as the alert is the button's.
    if matches!(app.ui.tool, Tool::Pen | Tool::CurvaturePen) && indexed_document(app) {
        let message = crate::i18n::fmt(tl!(crate::tools::brush_refusal::INDEXED), &[("tool", tl!("pen tool"))]);
        crate::dialogs::alerts::alert(app, message);
        return Ok(Value::Null);
    }
    if app.ui.tool == Tool::FreeformPen && indexed_document(app) {
        const INDEXED: &str = "Could not fill because it does not work with Indexed Color images (convert image to RGB Color mode to edit).";
        crate::dialogs::alerts::alert(app, tl!(INDEXED));
        return Ok(Value::Null);
    }
    super::cancel_stale_pen(app);
    if let Some(pen) = app.ui.pen.clone().filter(|p| p.draft.knots.len() >= 2) {
        let r = super::pen::make_shape_from_draft(app, &pen)?;
        super::host::drop_draft(app);
        return Ok(r);
    }
    let name =
        shape_source_path(app).ok_or_else(|| tl!("No path to make a shape from: draw one with the Pen tool or select one in the Paths panel.").to_string())?;
    let r = app.run(
        "path.toShape",
        json!({"name": name, "fill": super::shapes::fill_param(app), "stroke": super::shapes::stroke_param(app),
        "useAlignedRendering": app.ui.tool_options.align_edges}),
    )?;
    if name == "work" && app.ui.selected_path.as_deref() == Some("work") {
        app.ui.selected_path = None;
    }
    Ok(r)
}

/// Whether the active document is Indexed Color: the colour mode the reference application refuses the
/// pens for (#12910, #33443; the Freeform Pen's own wording is #12840). Bitmap, Duotone and Multichannel were
/// not measured and keep today's behaviour.
pub(super) fn indexed_document(app: &PhotocraftApp) -> bool {
    app.session.active().is_some_and(|st| st.doc.mode == photocraft_doc::ColorMode::Indexed)
}

/// The path Make Shape makes a shape from without a draft: [`active_path_name`] when it is the
/// Work Path or a saved path, never a layer's own path (that would duplicate the shape or mask).
pub fn shape_source_path(app: &PhotocraftApp) -> Option<String> {
    active_path_name(app).filter(|n| n != "layer")
}

/// After the Pen or Path Selection tool made a selection from the path `name` (⌘↩, the canvas
/// menu's Make Selection…), Photoshop deselects it in the Paths panel and stops drawing it; the
/// path itself stays (#6079). The Work Path is hidden too when a saved path was loaded, so no
/// path is the target path afterwards. A shape layer's path or vector mask (`"layer"`) stays the active
/// path, so layer targeting is unchanged.
pub(crate) fn deselect_loaded_path(app: &mut PhotocraftApp, name: &str) {
    if name == "layer" && !active_path_is_saved(app) {
        return;
    }
    app.ui.selected_path = None;
    app.ui.selected_path_saved = false;
    // Whichever path was loaded, nothing is the target path afterwards: a shown Work Path would
    // otherwise become the active path (a second ⌘↩ or the canvas menu's Delete Path acting on it).
    app.ui.hidden_work_path = app.session.active().and_then(|st| st.doc.work_path.clone().map(|p| (st.doc.id.0, p)));
}

/// Path Selection has components of the saved path targeted in the Paths panel, or of another saved path selected with
/// it (#29911), selected: what its bare Enter and Esc deselect (#13287).
pub(crate) fn saved_path_components_selected(app: &PhotocraftApp) -> bool {
    match crate::path_components::selected(app) {
        Some((PathRef::Saved(i), ..)) => target_saved_path_selected(app, i) || super::several_paths::also_editable(app).any(|(r, _)| r == PathRef::Saved(i)),
        _ => false,
    }
}

/// Is the saved path at `index` the one targeted in the Paths panel?
fn target_saved_path_selected(app: &PhotocraftApp, index: usize) -> bool {
    selected_saved_path_index(app).is_some_and(|(target, _)| target == index)
}

/// Is the active document's Work Path drawn and edited on the canvas? Not after
/// [`deselect_loaded_path`] hid it, until the Work Path is selected again in the Paths panel (which
/// ends the hide; a saved path or a layer's path doesn't show it) or it changes (a new one drawn, Make Work Path,
/// `path.set`…) (#6079), and not with Convert Point after its Escape put it away (#12745).
pub(crate) fn work_path_shown(app: &PhotocraftApp) -> bool {
    app.session.active().is_none_or(|st| work_path_shown_in(app, &st.doc))
}

/// [`work_path_shown`] for `doc`, which the canvas may draw while another document is already
/// active (the frame a click into another arranged tile activates it). The Paths panel's
/// selection belongs to the active document only.
pub(crate) fn work_path_shown_in(app: &PhotocraftApp, doc: &Document) -> bool {
    let active = app.session.active().is_some_and(|st| st.doc.id == doc.id);
    if active && app.ui.selected_path.as_deref() == Some("work") {
        return true;
    }
    if active && crate::direct_select::work_path_put_away(app) {
        return false;
    }
    let Some((id, hidden)) = &app.ui.hidden_work_path else { return true };
    doc.id.0 != *id || doc.work_path.as_ref() != Some(hidden)
}

// ---------------------------------------------------------------------------------------------
// Path Selection

/// The work or saved path explicitly selected in the Paths panel, by name, and its geometry. Only
/// such a selection overrides the active layer's path.
pub(super) fn selected_document_geometry(app: &PhotocraftApp) -> Option<(String, &Path)> {
    let st = app.session.active()?;
    match app.ui.selected_path.as_deref()? {
        "work" => st.doc.work_path.as_ref().map(|p| ("work".into(), p)),
        "layer" if active_path_is_saved(app) => st.doc.paths.iter().find(|p| p.name == "layer").map(|p| ("layer".into(), &p.path)),
        "layer" => None,
        name => st.doc.paths.iter().find(|p| p.name == name).map(|p| (p.name.clone(), &p.path)),
    }
}

/// Whether a pixel selection, a mask or a channel is what a transform would take before the path selected in the Paths
/// panel.
fn other_target(app: &PhotocraftApp) -> bool {
    // `paint_target` answers "pixels" for a non-raster layer even with a colour channel targeted, so the
    // engine's own colour selection is asked too: Rotate and Flip keep refusing there as before.
    app.session.active().is_some_and(|st| st.doc.selection.is_some())
        || targeted_vector_mask_id(app).is_some()
        || crate::canvas::paint_target(app) != "pixels"
        || photocraft_engine::color_channels::selected(&app.session).is_some()
}

/// The work path while it is the path selected in the Paths panel, whatever the tool, for Edit ›
/// Transform's Rotate and Flip (#29734). `None` with a selection, a targeted mask or channel, and
/// for saved paths: these transform what they did before.
pub(crate) fn selected_work_path(app: &PhotocraftApp) -> Option<&Path> {
    let (name, path) = selected_document_geometry(app).filter(|_| !other_target(app))?;
    (name == "work" && app.ui.selected_path.as_deref() == Some("work")).then_some(path)
}

/// The targeted vector mask of the active layer, if the Layers panel targets it.
pub(crate) fn targeted_vector_mask(app: &PhotocraftApp) -> Option<(u64, Path)> {
    let id = targeted_vector_mask_id(app)?;
    let mask = app.session.active()?.doc.layer(photocraft_doc::LayerId(id))?.vector_mask.as_ref()?;
    Some((id, mask.path.clone()))
}

pub(crate) fn targeted_vector_mask_id(app: &PhotocraftApp) -> Option<u64> {
    let st = app.session.active()?;
    let l = st.active_layer.and_then(|id| st.doc.layer(id))?;
    let targeted = app.ui.vector_mask_target || st.channel_view.target == photocraft_engine::channel_cmds::ChannelTarget::VectorMask;
    (targeted && !matches!(l.content, LayerContent::Shape(_))).then_some(())?;
    l.vector_mask.as_ref().map(|_| l.id.0)
}

/// The active type layer's path in document space, if it is type on a path (#9114).
pub(crate) fn active_type_path(app: &PhotocraftApp) -> Option<(u64, Path)> {
    let st = app.session.active()?;
    let l = st.active_layer.and_then(|id| st.doc.layer(id))?;
    match &l.content {
        LayerContent::Text(t) => photocraft_engine::type_extra_cmds::type_path(t).map(|p| (l.id.0, p)),
        _ => None,
    }
}

/// The active shape layer's path, if the active layer is a shape layer.
pub(crate) fn active_shape_path(app: &PhotocraftApp) -> Option<(u64, Path)> {
    let st = app.session.active()?;
    let l = st.active_layer.and_then(|id| st.doc.layer(id))?;
    match &l.content {
        LayerContent::Shape(sh) => Some((l.id.0, sh.path.clone())),
        _ => None,
    }
}

/// What ⌫ / Delete does with the Curvature Pen's selected anchors when the key reaches the app and not the path
/// overlay.
pub(crate) enum CurvatureDelete {
    /// Remove these anchors `[subpath, knot]` of the path.
    Anchors(PathRef, Vec<[usize; 2]>),
    /// Every anchor of a vector mask is selected: the mask's path goes as a whole, with this command.
    Command(&'static str, Value),
    /// Every anchor of the Work Path or of the active shape layer's path is selected: the whole path, or that layer by
    /// its ID, goes in one step. The caller deletes it itself, never through the generic Delete, which could pick a
    /// pixel selection's Clear, a targeted mask or every selected layer.
    Whole(PathRef),
    /// Every anchor is selected on a path that cannot go as a whole (a Type Path, or a shape layer that is not the
    /// active one): nothing changes, and this is said on the status bar.
    Refused(&'static str),
}

/// What ⌫ / Delete does with `anchors` selected on `target` with the Curvature Pen. With every anchor selected the
/// path goes as a whole: one by one, the last anchor is refused and a one-anchor path stays. A saved path may stay
/// empty, so its anchors go one by one. The app's key route and the path overlay's own key both ask this.
pub(crate) fn curvature_delete_of(app: &PhotocraftApp, target: PathRef, anchors: &[[usize; 2]]) -> CurvatureDelete {
    let mut selected = anchors.to_vec();
    selected.sort_unstable();
    selected.dedup();
    let whole = crate::direct_select::path_of(app, &target).is_some_and(|path| path.subpaths.iter().flat_map(|sp| &sp.knots).count() <= selected.len());
    if !whole {
        return CurvatureDelete::Anchors(target, anchors.to_vec());
    }
    match target {
        PathRef::Work => CurvatureDelete::Whole(target),
        PathRef::Layer(id) if active_shape_path(app).is_some_and(|(shape, _)| shape == id) => CurvatureDelete::Whole(target),
        PathRef::Layer(id) if targeted_vector_mask_id(app) == Some(id) => CurvatureDelete::Command("path.delete", json!({"name": "layer", "layer": id})),
        PathRef::Layer(_) => CurvatureDelete::Refused("Select the shape layer to delete it with all of its anchors"),
        PathRef::TypePath(_) => CurvatureDelete::Refused("Can't delete every anchor of a Type Path"),
        PathRef::Saved(_) | PathRef::Pen => CurvatureDelete::Anchors(target, anchors.to_vec()),
    }
}

/// What ⌫ / Delete removes when the key reaches the app and not the path overlay: the Curvature Pen's selected
/// anchors. An anchor a click on a segment just added is selected but does not have the keyboard, so the overlay
/// never sees the key (#33124). With every anchor of the Work Path or of the active shape layer's path selected the
/// whole path or layer goes ([`CurvatureDelete::Whole`]).
pub(crate) fn delete_key_curvature_anchors(app: &PhotocraftApp) -> Option<CurvatureDelete> {
    let ds = &app.ui.direct_selection;
    let usable = app.ui.tool == Tool::CurvaturePen
        && app.ui.pen.is_none()
        && app.ui.transform.is_none()
        && ds.editing.is_none()
        && !ds.anchors.is_empty()
        && app.ui.view.shows(app.active_show().target_path)
        && crate::direct_select::still_valid(app, ds);
    let target = ds.target.filter(|target| usable && crate::direct_select::writable(app, target))?;
    Some(curvature_delete_of(app, target, &ds.anchors))
}

/// Does ⌫ / Delete delete the work path? With the Pen, Freeform Pen, Curvature Pen or Path
/// Selection tool, no path being drawn and the work path the one these tools show and edit (no
/// shape layer or targeted vector mask in front of it), as in Photoshop (#5702, #12695). It was
/// drawn whenever one of these tools was active, but the key reached Edit › Clear, so it looked
/// impossible to delete. A selected anchor goes first (the overlay's own key). With several paths
/// selected, the path the tools act on is the one their selection is on ([`acting_path`], #29911): the work path
/// selected beside a saved path goes with a component of it selected, and components selected on a saved path beside
/// the work path are deleted instead of the work path.
pub(crate) fn delete_key_deletes_work_path(app: &PhotocraftApp) -> bool {
    matches!(app.ui.tool, Tool::Pen | Tool::FreeformPen | Tool::CurvaturePen | Tool::PathSelection)
        && app.ui.pen.is_none()
        && app.ui.transform.is_none()
        && app.ui.view.shows(app.active_show().target_path)
        && matches!(acting_path(app), Some((PathRef::Work, _)))
}

/// What ⌫ / Delete does with a shape tool in Path mode and the Work Path selected, as a drag leaves it (#33236): the
/// shape just drawn goes, and the next press deletes the rest of the path. Only where the key would delete the layer: a
/// pixel selection, a targeted mask or channel, Quick Mask and a selected smart filter keep their own Delete.
fn delete_key_after_path_drag(app: &PhotocraftApp) -> Option<(&'static str, Value)> {
    let usable = super::is_shape_tool(app.ui.tool)
        && super::options::draws_path(&app.ui.tool_options)
        && app.ui.selected_path.as_deref() == Some("work")
        && app.ui.pen.is_none()
        && app.ui.transform.is_none()
        && app.ui.view.shows(app.active_show().target_path)
        && crate::panels::listed_filter(app).is_none()
        && crate::shortcut_dispatch::delete_key_command(app, "edit.clear".into()) == "layer.delete";
    usable.then_some(())?;
    let doc = &app.session.active()?.doc;
    let path = doc.work_path.as_ref()?;
    // Any other change of the path (an edit, Undo) leaves no shape just drawn on it.
    let drawn = app.ui.drawn_work_path.as_ref().filter(|(id, left, _)| *id == doc.id.0 && left == path);
    Some(match drawn {
        Some(&(.., first)) if first > 0 => {
            // A custom shape can add more than one component.
            let heads: Vec<usize> = path.components().iter().map(|c| c.start).filter(|start| *start >= first).collect();
            ("path.deleteComponents", json!({"name": "work", "subpaths": heads}))
        }
        Some(_) => ("path.delete", json!({"name": "work", "historyName": "Delete Selection"})),
        None => ("path.delete", json!({"name": "work"})),
    })
}

/// What ⌫ / Delete edits besides an anchor (the overlay's own key): the command and its params.
/// With Direct Selection, Add or Delete Anchor Point (#33040) or Convert Point (#33113), a clicked segment (`[subpath, knot]`
/// it leaves) and no selected anchor, the segment goes on its own: its anchors stay and the subpath opens there, as in
/// Photoshop (#13203). With nothing selected, the path these tools target is deleted: a
/// saved path, the work path or a vector mask; after an anchor's delete on another of the paths selected together, that
/// path (#29911). The work path with the Pen, Freeform Pen,
/// Curvature Pen or Path Selection is [`delete_key_deletes_work_path`]. With Path Selection on a
/// shape layer, a saved path or a vector mask, the selected components go
/// (`path.deleteComponents`), or with none selected the targeted saved path (#13269); the layer
/// stays. On a shape layer with nothing selected Direct Selection and the anchor tools delete the layer (#13291). A
/// shape tool in Path mode is [`delete_key_after_path_drag`].
pub(crate) fn delete_key_edits_path(app: &PhotocraftApp) -> Option<(&'static str, Value)> {
    if delete_key_deletes_work_path(app) {
        return Some(("path.delete", json!({"name": "work"})));
    }
    if let Some(edit) = delete_key_after_path_drag(app) {
        return Some(edit);
    }
    if app.ui.tool == Tool::PathSelection
        && app.ui.pen.is_none()
        && app.ui.transform.is_none()
        && app.ui.direct_selection.editing.is_none()
        && app.ui.view.shows(app.active_show().target_path)
    {
        return match crate::path_components::selected(app) {
            Some((target @ (PathRef::Layer(_) | PathRef::Saved(_)), _, heads)) => {
                let mut params = target.params(app);
                params["subpaths"] = json!(heads);
                Some(("path.deleteComponents", params))
            }
            Some(_) => None,
            // Nothing selected: the saved path the tools act on, which a delete of components left selected on another of
            // the paths selected together (#29911), else the targeted one.
            None => {
                let i = match other_selected_path(app) {
                    Some(PathRef::Saved(i)) => i,
                    _ => selected_saved_path_index(app)?.0,
                };
                Some(("path.delete", PathRef::Saved(i).params(app)))
            }
        };
    }
    let ds = &app.ui.direct_selection;
    let usable = matches!(app.ui.tool, Tool::DirectSelection | Tool::AddAnchorPoint | Tool::DeleteAnchorPoint | Tool::ConvertPoint)
        && app.ui.pen.is_none()
        && app.ui.transform.is_none()
        && ds.editing.is_none()
        && app.ui.view.shows(app.active_show().target_path);
    usable.then_some(())?;
    let holds = crate::direct_select::still_valid(app, ds);
    if holds
        && ds.anchors.is_empty()
        && let (Some([s, k]), Some(target)) = (ds.segment, ds.target)
    {
        let (_, path) = crate::direct_select::candidates(app).into_iter().find(|(r, _)| *r == target)?;
        path.subpaths.get(s)?.knots.get(k)?;
        crate::direct_select::writable(app, &target).then_some(())?;
        let mut params = json!({"subpath": s, "knot": k});
        if let (Some(p), Some(t)) = (params.as_object_mut(), target.params(app).as_object()) {
            p.extend(t.clone());
        }
        return Some(("path.deleteSegment", params));
    }
    (!holds || (ds.anchors.is_empty() && ds.segment.is_none())).then_some(())?;
    let st = app.session.active()?;
    // Nothing selected on a path selected with the target path, which an anchor's delete left selected: that path goes.
    let selected_with = ds.target.filter(|r| holds && super::several_paths::also_editable(app).any(|(other, _)| other == *r));
    match selected_with.or_else(|| target_path(app).map(|(r, _)| r))? {
        PathRef::Work => Some(("path.delete", json!({"name": "work"}))),
        PathRef::Saved(i) => Some(("path.delete", json!({"name": st.doc.paths.get(i)?.name}))),
        // One "Delete Path" step; the Paths panel's trash keeps `layer.vectorMask.delete` (#13291).
        PathRef::Layer(id) if targeted_vector_mask_id(app) == Some(id) => Some(("path.delete", json!({"name": "layer", "layer": id}))),
        // A shape layer's own path: measured (#13291), the key deletes the whole shape layer ("Delete Layer"), so fall through to the layer delete.
        _ => None,
    }
}

/// The path of Direct Selection's or Path Selection's valid selection when it is one of the paths selected with the
/// target path (#29911), not the target path itself.
pub(crate) fn other_selected_path(app: &PhotocraftApp) -> Option<PathRef> {
    let ds = &app.ui.direct_selection;
    let selected = ds.target?;
    let on_other = target_path(app).is_some_and(|(r, _)| r != selected) && super::several_paths::also_editable(app).any(|(other, _)| other == selected);
    (on_other && crate::direct_select::still_valid(app, ds)).then_some(selected)
}

/// The other selected path ⌫ / Delete is about to delete components of, see [`keep_after_delete_key`].
pub(crate) fn delete_key_other_path(app: &PhotocraftApp, command: &str) -> Option<PathRef> {
    (command == "path.deleteComponents").then(|| other_selected_path(app)).flatten()
}

/// After ⌫ / Delete deleted components of `path`, one of the paths selected with the target path: the selection stays
/// on it with nothing selected, so the next press deletes that path and not the target path (#29911).
pub(crate) fn keep_after_delete_key(app: &mut PhotocraftApp, path: PathRef) {
    app.ui.direct_selection = crate::direct_select::edits::nothing_selected_on(app, path);
}

/// The anchors ⌫ / Delete removes when the key reaches the app instead of the path overlay: Direct
/// Selection's selected anchors and their path. A marquee leaves the keyboard on the canvas rather
/// than on an anchor, so the overlay never sees the key, which then deleted the active layer.
pub(crate) fn delete_key_deletes_anchors(app: &PhotocraftApp) -> Option<(PathRef, Vec<[usize; 2]>)> {
    let ds = &app.ui.direct_selection;
    let usable = app.ui.tool == Tool::DirectSelection
        && app.ui.pen.is_none()
        && app.ui.transform.is_none()
        && ds.editing.is_none()
        && !ds.anchors.is_empty()
        && app.ui.view.shows(app.active_show().target_path)
        && crate::direct_select::still_valid(app, ds);
    usable.then_some(())?;
    let target = ds.target?;
    crate::direct_select::writable(app, &target).then_some(())?;
    Some((target, ds.anchors.clone()))
}

/// The path Path Selection edits: the selected Work or saved path, the targeted vector mask, the
/// active shape layer's path (both `PathRef::Layer`), else the work path.
pub(super) fn target_path(app: &PhotocraftApp) -> Option<(PathRef, Path)> {
    target_path_ref(app).map(|(target, path)| (target, path.clone()))
}

fn target_path_ref(app: &PhotocraftApp) -> Option<(PathRef, &Path)> {
    let st = app.session.active()?;
    match app.ui.selected_path.as_deref() {
        Some("work") => {
            if let Some(path) = st.doc.work_path.as_ref() {
                return Some((PathRef::Work, path));
            }
        }
        Some(name) if name != "layer" || active_path_is_saved(app) => {
            if let Some((index, saved)) = st.doc.paths.iter().enumerate().find(|(_, saved)| saved.name == name) {
                return Some((PathRef::Saved(index), &saved.path));
            }
        }
        _ => {}
    }
    if let Some(id) = targeted_vector_mask_id(app)
        && let Some(mask) = st.doc.layer(photocraft_doc::LayerId(id)).and_then(|layer| layer.vector_mask.as_ref())
    {
        return Some((PathRef::Layer(id), &mask.path));
    }
    if let Some(layer) = st.active_layer.and_then(|id| st.doc.layer(id))
        && let LayerContent::Shape(shape) = &layer.content
    {
        return Some((PathRef::Layer(layer.id.0), &shape.path));
    }
    st.doc.work_path.as_ref().filter(|_| work_path_shown_in(app, &st.doc)).map(|path| (PathRef::Work, path))
}

/// The path the tools act on as a whole (a drag, a box of Free Transform): [`target_path_ref`], unless the selection
/// held by Direct Selection or Path Selection is on one of the paths selected with it in the Paths panel (#29911), which
/// is then the path being edited.
pub(super) fn acting_path(app: &PhotocraftApp) -> Option<(PathRef, Path)> {
    acting_path_ref(app).map(|(target, path)| (target, path.clone()))
}

fn acting_path_ref(app: &PhotocraftApp) -> Option<(PathRef, &Path)> {
    let target = target_path_ref(app);
    let ds = &app.ui.direct_selection;
    if let Some(selected) = ds.target
        && target.is_some_and(|(r, _)| r != selected)
        && crate::direct_select::still_valid(app, ds)
        && let Some(other) = super::several_paths::also_editable(app).find(|(r, _)| *r == selected)
    {
        return Some(other);
    }
    target
}

/// A handle this close to its anchor is retracted for the engine's `bend_segment`, but the
/// overlay's `is_straight` compares exactly, so such a handle is set equal to its anchor.
const RETRACTED: f64 = 1e-9;

/// The overlay's `EditPath` of a document path, keyed `key` (`PathRef::key`). A Type Path takes no copies of its
/// subpaths: Direct Selection's ⌥ drag on its segment moves the subpath.
pub(crate) fn edit_path(path: &Path, key: u64) -> EditPath {
    let point = |p: &photocraft_geom::Point| EditPoint::new(p.x, p.y);
    let handle = |anchor: EditPoint, h: &photocraft_geom::Point| {
        let h = point(h);
        if h.distance(anchor) < RETRACTED { anchor } else { h }
    };
    let subpaths = path
        .subpaths
        .iter()
        .map(|s| {
            let knots = s
                .knots
                .iter()
                .map(|k| {
                    let anchor = point(&k.anchor);
                    EditKnot::new(anchor, handle(anchor, &k.in_ctrl), handle(anchor, &k.out_ctrl), k.smooth)
                })
                .collect();
            EditSubpath::new(knots, s.closed)
        })
        .collect();
    let copies = !matches!(PathRef::from_key(key), Some(PathRef::TypePath(_)));
    EditPath::new(key, subpaths).copies(copies)
}

/// Edit › Free Transform Path (⌘T): the path the box transforms and `path.transform`'s params that
/// name it. With a path tool it is the one Path Selection edits, or the other selected path Direct
/// Selection has anchors or a segment selected on ([`tool_free_transform_path`], [`acting_path`]), with any other tool the one selected in the Paths panel
/// ([`panel_path`], #29673).
pub(crate) fn free_transform_path(app: &PhotocraftApp) -> Option<(Value, Path)> {
    tool_free_transform_path(app).or_else(|| {
        let (target, path) = panel_path(app)?;
        Some((target.params(app), path.clone()))
    })
}

/// Whether [`free_transform_path`] is a work or saved path, not a layer's own. Asked by the menu facts every frame, so
/// it copies no path.
pub(crate) fn transforms_document_path(app: &PhotocraftApp) -> bool {
    let path = if tool_transforms_path(app) { target_path_ref(app).filter(|(_, path)| path.control_bounds().is_some()) } else { panel_path(app) };
    path.is_some_and(|(target, _)| matches!(target, PathRef::Work | PathRef::Saved(_)))
}

/// The work or saved path selected in the Paths panel, whatever the tool, while Edit › Free
/// Transform Path takes it instead of the layer (#29673). `None` with a pixel selection, a targeted
/// mask or channel, or a path still being drawn: those were not measured and keep the layer's box.
pub(crate) fn panel_path(app: &PhotocraftApp) -> Option<(PathRef, &Path)> {
    selected_document_geometry(app)?;
    let other = app.ui.pen.is_some() || other_target(app);
    let (target, path) = target_path_ref(app).filter(|_| !other)?;
    path.control_bounds()?;
    Some((target, path))
}

/// Whether the tool itself makes ⌘T transform a path: Path Selection, Direct Selection, and Add or Delete Anchor Point while it has
/// anchors selected (#33087, #33464).
fn tool_transforms_path(app: &PhotocraftApp) -> bool {
    matches!(app.ui.tool, Tool::PathSelection | Tool::DirectSelection) || free_transform_points(app)
}

/// [`free_transform_path`] while [`tool_transforms_path`], else `None`. Asked by the boxes a
/// press on the layer's own handles opens, whatever the Paths panel has selected: Move's Show Transform Controls and the
/// Frame tool.
///
/// Free Transform Points (#13209): when Direct Selection has anchors selected on that same path, the
/// params name those anchors as well, so the box transforms only them, and
/// [`free_transform_point_bounds`] is the frame they span. The reference application applies it to
/// anchors of a work or saved path, of a shape layer's path or of a vector mask, in one subpath or
/// across several (#16902). A selection spanning no area (one straight anchor, anchors on one line)
/// frames its whole component and moves only those anchors (#19684). A segment on its own and no
/// selection keep today's whole-path transform. The Add and Delete Anchor Point tools transform the anchors
/// they have selected the same way (#33087, #33464); without any, their ⌘T stays on the layer.
pub(crate) fn tool_free_transform_path(app: &PhotocraftApp) -> Option<(Value, Path)> {
    if !tool_transforms_path(app) {
        return None;
    }
    // Anchors or a segment selected on another of the selected paths are the ones the box transforms, on that path. A
    // selection left empty there (⌫ / Delete keeps the path for the next press) is no such selection: the target is.
    let ds = &app.ui.direct_selection;
    let (target, path) = if ds.anchors.is_empty() && ds.segment.is_none() { target_path(app) } else { acting_path(app) }?;
    path.control_bounds()?;
    let mut params = target.params(app);
    if let Some(anchors) = free_transform_anchor_selection(app, target, &path) {
        params.as_object_mut()?.insert("anchors".into(), json!(anchors));
    }
    Some((params, path))
}

/// The tools whose selected anchors Free Transform Points transforms: Direct Selection, Add Anchor Point (#33087) and
/// Delete Anchor Point (#33464).
fn transforms_points(tool: Tool) -> bool {
    matches!(tool, Tool::DirectSelection | Tool::AddAnchorPoint | Tool::DeleteAnchorPoint)
}

/// Whether ⌘T would open Free Transform Points (#16902): the tool ([`transforms_points`]) has anchors selected that
/// the box would transform on their own. The Edit menu then reads Free Transform Points and Transform
/// Points. Asked by the menu facts every frame, so it returns before looking at a path when no
/// anchor is selected, and makes the same checks as [`free_transform_path`] without building its
/// params.
pub(crate) fn free_transform_points(app: &PhotocraftApp) -> bool {
    if !transforms_points(app.ui.tool) || app.ui.direct_selection.anchors.is_empty() {
        return false;
    }
    let Some((target, path)) = acting_path_ref(app) else { return false };
    path.control_bounds().is_some() && selected_points_span(app, target, path)
}

/// The path the image task bar's Free Transform icon transforms instead of the layer, whatever the
/// tool (#19686), and `path.transform`'s params that name it, as [`free_transform_path`] builds them.
/// On any pixel layer, the Background included, the work or saved path active in the Paths panel,
/// clicked on the canvas or not (#28377); on a pixel layer other than the Background also the work
/// or saved path a selected component belongs to (the one Path Selection edits). Other layers and
/// states give `None`, so the icon runs Edit › Free Transform, which
/// takes [`free_transform_path`]'s path, else the layer (#29673). With several paths selected in
/// the Paths panel, all of them, on any pixel layer (#28380).
pub(crate) fn task_bar_free_transform_path(app: &PhotocraftApp) -> Option<(Value, Path)> {
    let st = app.session.active()?;
    let id = st.active_layer?;
    if !matches!(st.doc.layer(id)?.content, LayerContent::Raster(_)) {
        return None;
    }
    if let Some(several) = super::several_paths::transform_target(app) {
        return Some(several);
    }
    let (target, path) = target_path(app)?;
    if !matches!(target, PathRef::Work | PathRef::Saved(_)) {
        return None;
    }
    let active_in_panel = selected_document_geometry(app).is_some();
    if !active_in_panel && (st.doc.is_background(id) || crate::path_components::selected(app)?.0 != target) {
        return None;
    }
    path.control_bounds()?;
    let mut params = target.params(app);
    if let Some(anchors) = free_transform_anchor_selection(app, target, &path) {
        params.as_object_mut()?.insert("anchors".into(), json!(anchors));
    }
    Some((params, path))
}

/// The anchors Free Transform Points acts on: the tool's own anchor selection of the path the box
/// transforms (a work or saved path, a shape layer's path or a vector mask), in one subpath or
/// several (#16902). `None` keeps the whole-path transform. Every index addresses a knot of `path`
/// and the selection is still the one this document and revision made, so a selection left over from
/// elsewhere cannot name a point that is not there.
fn free_transform_anchor_selection(app: &PhotocraftApp, target: PathRef, path: &Path) -> Option<Vec<[usize; 2]>> {
    selected_points_span(app, target, path).then(|| app.ui.direct_selection.anchors.clone())
}

/// Whether the tool's anchor selection is one [`free_transform_anchor_selection`] hands the box:
/// every index addresses a knot of `path` ([`point_frame`] checks each).
fn selected_points_span(app: &PhotocraftApp, target: PathRef, path: &Path) -> bool {
    if !transforms_points(app.ui.tool) || !matches!(target, PathRef::Work | PathRef::Saved(_) | PathRef::Layer(_)) {
        return false;
    }
    let ds = &app.ui.direct_selection;
    if ds.anchors.is_empty() || ds.editing.is_some() || ds.segment.is_some() || ds.target != Some(target) || !crate::direct_select::still_valid(app, ds) {
        return false;
    }
    // One straight anchor, or anchors on one line, span no area: the box then frames their whole
    // component and still moves only them (#19684), see [`free_transform_point_bounds`].
    point_frame(path, &ds.anchors).is_some()
}

/// The anchors Free Transform Points params name (`[subpath, knot]`, as `path.moveAnchors` names
/// them); `None` when the params transform the whole path (#13209).
pub(crate) fn free_transform_point_anchors(params: &Value) -> Option<Vec<[usize; 2]>> {
    let list = params.get("anchors")?.as_array()?;
    let mut out = Vec::with_capacity(list.len());
    for a in list {
        let pair = a.as_array().filter(|pair| pair.len() == 2)?;
        let (Some(s), Some(k)) = (pair[0].as_u64(), pair[1].as_u64()) else { return None };
        let (Ok(s), Ok(k)) = (usize::try_from(s), usize::try_from(k)) else { return None };
        out.push([s, k]);
    }
    (!out.is_empty()).then_some(out)
}

/// The frame the Free Transform box opens over: the bounds of the anchors and their own handles the
/// params name (Free Transform Points, #13209), so the options bar reads the selection's X, Y, W and
/// H. When the anchors span no area (one straight anchor, or anchors on one line), the box frames the
/// whole component they sit on, as the reference application does, and still moves only them
/// (#19684). `None` when the params name no anchors: the whole path's control bounds then frame the
/// box.
pub(crate) fn free_transform_point_bounds(params: &Value, path: &Path) -> Option<(f64, f64, f64, f64)> {
    let anchors = free_transform_point_anchors(params)?;
    let frame @ (x0, y0, x1, y1) = point_frame(path, &anchors)?;
    if x1 > x0 && y1 > y0 {
        return Some(frame);
    }
    let mut component: Vec<[usize; 2]> = Vec::new();
    for &[s, _] in &anchors {
        if !component.iter().any(|&[c, _]| c == s) {
            component.extend((0..path.subpaths.get(s)?.knots.len()).map(|k| [s, k]));
        }
    }
    point_frame(path, &component)
}

/// The bounds the knots `anchors` span: their anchors and their own handles, the same measure
/// [`Path::control_bounds`] is for the whole path. `None` when an index is not a knot of `path`.
fn point_frame(path: &Path, anchors: &[[usize; 2]]) -> Option<(f64, f64, f64, f64)> {
    let mut frame: Option<(f64, f64, f64, f64)> = None;
    for &[s, k] in anchors {
        let node = path.subpaths.get(s)?.knots.get(k)?;
        for p in [node.anchor, node.in_ctrl, node.out_ctrl] {
            frame = Some(match frame {
                Some((x0, y0, x1, y1)) => (x0.min(p.x), y0.min(p.y), x1.max(p.x), y1.max(p.y)),
                None => (p.x, p.y, p.x, p.y),
            });
        }
    }
    frame
}

fn point_in_subpath(sp: &photocraft_doc::vector::Subpath, pt: [f64; 2]) -> bool {
    if !sp.closed || sp.knots.len() < 3 {
        return false;
    }
    let mut inside = false;
    let n = sp.knots.len();
    for i in 0..n {
        let j = (i + 1) % n;
        let xi = sp.knots[i].anchor.x;
        let yi = sp.knots[i].anchor.y;
        let xj = sp.knots[j].anchor.x;
        let yj = sp.knots[j].anchor.y;
        let intersect = ((yi > pt[1]) != (yj > pt[1])) && (pt[0] < (xj - xi) * (pt[1] - yi) / (yj - yi) + xi);
        if intersect {
            inside = !inside;
        }
    }
    inside
}

/// The topmost visible shape layer under `at` (document coordinates):
/// hits the shape path or anchor within `tol`, or any non-transparent pixel of the shape's raster surface,
/// or point inside the shape's filled geometry.
pub fn pick_shape_at(doc: &Document, at: [f64; 2], tol: f64) -> Option<photocraft_doc::LayerId> {
    pick_shape_among(doc, at, tol, |_| true)
}

/// The shape Path Selection picks at `at`: with Select: All Layers any shape ([`pick_shape_at`]), with Active Layers
/// only a shape of a selected layer (#13272).
pub(crate) fn path_selection_pick(app: &PhotocraftApp, at: [f64; 2], tol: f64) -> Option<photocraft_doc::LayerId> {
    let st = app.session.active()?;
    if app.ui.tool_options.path_select_all_layers {
        return pick_shape_at(&st.doc, at, tol);
    }
    let selected = st.selected_layers();
    pick_shape_among(&st.doc, at, tol, |id| selected.contains(&id))
}

/// [`pick_shape_at`] among the layers `keep` accepts.
fn pick_shape_among(doc: &Document, at: [f64; 2], tol: f64, keep: impl Fn(photocraft_doc::LayerId) -> bool) -> Option<photocraft_doc::LayerId> {
    let (x, y) = (at[0].floor() as i32, at[1].floor() as i32);
    for (path, _, l) in doc.walk().iter().rev() {
        if !l.visible || !(1..=path.len()).all(|n| doc.layer_at(&path[..n]).is_some_and(|a| a.visible)) || !keep(l.id) {
            continue;
        }
        let board = path.first().and_then(|i| doc.layers.get(*i)).and_then(|t| t.artboard());
        if board.is_some_and(|a| !a.rect.contains(x, y)) {
            continue;
        }
        if let LayerContent::Shape(sh) = &l.content
            && (shape_inked_at(l, sh, at, tol) || (sh.fill.is_some() && sh.path.subpaths.iter().any(|sp| point_in_subpath(sp, at))))
        {
            return Some(l.id);
        }
    }
    None
}

/// Whether the shape layer `id` has ink at `at`: its path or an anchor within `tol`, a non-transparent pixel of its
/// surface, or the live rectangle or ellipse it was drawn as. A hole of its fill rule has none, though the pick finds the
/// shape there ([`pick_shape_at`] counts the inside of each closed subpath).
pub(super) fn shape_inked_at_point(doc: &Document, id: photocraft_doc::LayerId, at: [f64; 2], tol: f64) -> bool {
    match doc.layer(id) {
        Some(l) => matches!(&l.content, LayerContent::Shape(sh) if shape_inked_at(l, sh, at, tol)),
        None => false,
    }
}

fn shape_inked_at(l: &photocraft_doc::Layer, sh: &photocraft_doc::ShapeLayer, at: [f64; 2], tol: f64) -> bool {
    if near_outline(&sh.path, at, tol) && photocraft_vector::edit::hit(&sh.path, photocraft_geom::Point::new(at[0], at[1]), tol, &[]).is_some() {
        return true;
    }
    if sh.fill.is_none() {
        return false;
    }
    let (x, y) = (at[0].floor() as i32, at[1].floor() as i32);
    if let Some(surf) = l.surface() {
        let mut px = [[0.0f32; 4]; 1];
        surf.read_rgba_into(photocraft_doc::Rect::from_xywh(x, y, 1, 1), &mut px);
        if px[0][3] > 0.0 {
            return true;
        }
    }
    match &sh.live {
        Some(photocraft_doc::LiveShape::Rect { rect, .. }) => {
            let x0 = rect[0].min(rect[0] + rect[2]);
            let x1 = rect[0].max(rect[0] + rect[2]);
            let y0 = rect[1].min(rect[1] + rect[3]);
            let y1 = rect[1].max(rect[1] + rect[3]);
            at[0] >= x0 && at[0] <= x1 && at[1] >= y0 && at[1] <= y1
        }
        Some(photocraft_doc::LiveShape::Ellipse { rect }) => {
            let rx = rect[2].abs() / 2.0;
            let ry = rect[3].abs() / 2.0;
            let cx = rect[0] + rect[2] / 2.0;
            let cy = rect[1] + rect[3] / 2.0;
            rx > 1e-6 && ry > 1e-6 && ((at[0] - cx) / rx).powi(2) + ((at[1] - cy) / ry).powi(2) <= 1.0
        }
        _ => false,
    }
}

/// Whether `at` lies within `tol` of the box round `path`'s anchors and control points, which
/// holds every curve of it (each segment stays inside its control points' hull). Outside it
/// `edit::hit` can't find an anchor or a segment, so the pick skips its curve sampling: the box's
/// side band asks on every hover frame, past every shape layer (#11473). The box is grown a hair
/// more than `tol` so rounding in the sampled distances never drops a hit.
fn near_outline(path: &Path, at: [f64; 2], tol: f64) -> bool {
    let Some((x0, y0, x1, y1)) = path.control_bounds() else { return false };
    let pad = tol * 1.001 + 1e-9 * (1.0 + at[0].abs() + at[1].abs());
    // Written so a NaN bound keeps the check (`edit::hit` decides), as an infinite one does.
    !(at[0] < x0 - pad || at[0] > x1 + pad || at[1] < y0 - pad || at[1] > y1 + pad)
}

/// How far a Path Selection drag from `start` to `end` moves its path: whole pixels. `None` for
/// a click (under half a pixel of travel), which picks a shape layer instead.
pub(super) fn path_selection_offset(start: [f64; 2], end: [f64; 2]) -> Option<[f64; 2]> {
    snapped_offset(start, end, [0.0; 2])
}

/// [`path_selection_offset`] with the pull of View › Snap To (`snap`) added before the rounding. The
/// click test reads the pointer's own travel, so a snap never turns a drag into a click.
fn snapped_offset(start: [f64; 2], end: [f64; 2], snap: [f64; 2]) -> Option<[f64; 2]> {
    let (dx, dy) = (end[0] - start[0], end[1] - start[1]);
    if dx.abs() + dy.abs() < 0.5 {
        return None;
    }
    Some([(dx + snap[0]).round(), (dy + snap[1]).round()])
}

/// The tight bounds of a path's outline, including Bézier extrema.
pub(crate) fn outline_bounds(path: &Path) -> Option<craft::behavior::kurbo::Rect> {
    use craft::behavior::kurbo::{CubicBez, ParamCurveExtrema, Rect};
    let point = |p: photocraft_geom::Point| EditPoint::new(p.x, p.y);
    let mut bounds: Option<Rect> = None;
    let mut add = |r: Rect| bounds = Some(bounds.map_or(r, |b| b.union(r)));
    for sub in &path.subpaths {
        let n = sub.knots.len();
        for knot in &sub.knots {
            add(Rect::from_points(point(knot.anchor), point(knot.anchor)));
        }
        // As `Subpath::segments`: a lone knot draws no segment, closed or not.
        let segments = if sub.closed && n >= 2 { n } else { n.saturating_sub(1) };
        for i in 0..segments {
            let (a, b) = (&sub.knots[i], &sub.knots[(i + 1) % n]);
            add(CubicBez::new(point(a.anchor), point(a.out_ctrl), point(b.in_ctrl), point(b.anchor)).bounding_box());
        }
    }
    bounds.filter(|b| [b.x0, b.y0, b.x1, b.y1].iter().all(|v| v.is_finite()))
}

/// The outline a Path Selection drag snaps to View › Snap To targets (#19817): the whole saved
/// path, or a writable live box shape (rectangle, ellipse, polygon, triangle) moved alone. The
/// Work Path, selected components of a path, several selected layers, a vector mask, a line, a
/// shape that is no longer a live box (rotated, skewed, drawn with the Pen) and one with Align
/// Edges are not measured and move unsnapped, as before. With its bounds come the path and the
/// shape layer it belongs to: a shape's snap draws smart guides, a saved path snaps with none (#19818).
fn snapped_outline(app: &PhotocraftApp) -> Option<(craft::behavior::kurbo::Rect, &Path, Option<photocraft_doc::LayerId>)> {
    if crate::path_components::moved_selected(app, [0.0; 2]).is_some() {
        return None;
    }
    let st = app.session.active()?;
    let (target, path) = acting_path_ref(app)?;
    match target {
        PathRef::Saved(_) => {}
        PathRef::Layer(id) => {
            if targeted_vector_mask_id(app) == Some(id) || st.selected_layers().len() > 1 || !crate::direct_select::writable(app, &target) {
                return None;
            }
            let LayerContent::Shape(shape) = &st.doc.layer(photocraft_doc::LayerId(id))?.content else { return None };
            let live_box = matches!(
                shape.live,
                Some(
                    photocraft_doc::LiveShape::Rect { .. }
                        | photocraft_doc::LiveShape::Ellipse { .. }
                        | photocraft_doc::LiveShape::Polygon { .. }
                        | photocraft_doc::LiveShape::Triangle { .. }
                )
            );
            if !live_box || shape.use_aligned_rendering {
                return None;
            }
        }
        PathRef::Work | PathRef::Pen | PathRef::TypePath(_) => return None,
    }
    let shape = match target {
        PathRef::Layer(id) => Some(photocraft_doc::LayerId(id)),
        _ => None,
    };
    Some((outline_bounds(path)?, path, shape))
}

/// How far View › Snap To pulls `moved`, the bounds of `path` after the pointer's `travel`, with the modifiers held
/// now (Control suspends it) and the canvas's pull distance, as `ToolContext::snap_rect` pulls a layer move; the
/// `shape` it belongs to is no target. For a shape with View › Show › Smart Guides on, the snap's smart guides go to
/// the host, each ending where the moved outline meets its line ([`meeting_line`]); a saved path snaps with none
/// (#19818).
fn outline_snap(
    app: &PhotocraftApp,
    cx: &mut craft::ui::canvas::ToolContext<'_>,
    path: &Path,
    moved: craft::behavior::kurbo::Rect,
    travel: craft::behavior::kurbo::Vec2,
    shape: Option<photocraft_doc::LayerId>,
) -> craft::behavior::kurbo::Vec2 {
    use craft::behavior::geometry::{SNAP_PX, SnapKinds};
    use craft::behavior::kurbo::Vec2;
    let (Some(idx), Some(reach)) = (app.session.active_index(), cx.space().map(|space| space.view.doc_len(SNAP_PX as f32))) else { return Vec2::ZERO };
    let options = crate::canvas::snap_ui::options(app, app.session.documents().get(idx).map(|st| st.doc.id));
    if !options.on || craft::ui::canvas::snap_suspended(cx.mods, craft::keymap::Platform::current(), options.suspend, false) {
        return Vec2::ZERO;
    }
    let targets = crate::canvas::snap_ui::canvas_targets(app, idx, shape);
    let (pull, lines) = targets.snap_rect_of(moved, reach, SnapKinds::ALL);
    if shape.is_some() && options.smart_guides {
        // Whole pixels, as `snapped_offset` moves the outline the preview shows and the release commits.
        let at = path.transform(&Affine::translate((travel.x + pull.x).round(), (travel.y + pull.y).round()));
        cx.add_snapped(lines.into_iter().map(|line| meeting_line(&targets, &at, line)));
    }
    pull
}

/// `line`, a smart guide of the snap of the moved outline `path`, reaching from the far end of its target to where
/// `path` meets the line, as in the reference application: an ellipse's edge line ends at its anchor on that edge,
/// not at the corner of its bounds. Full-canvas guides and guides already joining two centres keep their spans.
fn meeting_line(
    targets: &craft::behavior::geometry::SnapTargets,
    path: &Path,
    line: craft::behavior::geometry::SnapLine,
) -> craft::behavior::geometry::SnapLine {
    use craft::behavior::geometry::{SnapKind, SnapKinds};
    let Some(((from, to), touch)) = line.span.zip(meets(path, line.along, line.position)) else { return line };
    // The target the snap drew the line for: the first of its kind on that line, as `snap_rect_of` takes it.
    let Some((lo, hi)) = targets.nearest_within(line.along, line.position, Some(touch), 1e-9, SnapKinds::only(line.kind)).and_then(|t| t.span) else {
        return line;
    };
    // A centre-to-centre guide supplied by the snapper stops within the target's span.
    // An edge snapped to the same kind of target still spans both outlines.
    if line.kind == SnapKind::LayerCenter && (from > lo || to < hi) {
        return rounded_centre_line(path, line, (from, to), (lo, hi));
    }
    let mut ended = line;
    ended.span = Some((lo.min(touch.0), hi.max(touch.1)));
    ended
}

/// A centre-to-centre `line` whose moving end is the centre of `path`, the outline at the whole-pixel offset the release
/// commits, not the snapper's unrounded centre. The target's end stays: it is the end of `span` nearer the middle of
/// the target's extent `target`. A whole-pixel drag keeps the span it had.
fn rounded_centre_line(
    path: &Path,
    mut line: craft::behavior::geometry::SnapLine,
    span: (f64, f64),
    target: (f64, f64),
) -> craft::behavior::geometry::SnapLine {
    use craft::behavior::geometry::{across_axis, coordinate_across};
    let Some(b) = outline_bounds(path) else { return line };
    let centre = EditPoint::new((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0);
    let moving = coordinate_across(across_axis(line.along), centre);
    let middle = (target.0 + target.1) / 2.0;
    let fixed = if (span.0 - middle).abs() <= (span.1 - middle).abs() { span.0 } else { span.1 };
    line.span = Some((fixed.min(moving), fixed.max(moving)));
    line
}

/// Where the outline of `path` meets the line at `position` that runs `along` an axis, as the extent along that line:
/// its anchors, curve extremes and crossings on the line. `None` when it does not reach the line.
fn meets(path: &Path, along: craft::behavior::Axis, position: f64) -> Option<(f64, f64)> {
    use craft::behavior::Axis;
    use craft::behavior::geometry::{across_axis, coordinate_across};
    use craft::behavior::kurbo::{CubicBez, Line, ParamCurve, ParamCurveExtrema, PathSeg};
    // Snapped offsets are whole pixels; this only absorbs the rounding of a curve's extreme.
    const ON_LINE: f64 = 1e-3;
    let point = |p: photocraft_geom::Point| EditPoint::new(p.x, p.y);
    let across = |p: EditPoint| coordinate_across(along, p);
    let on = |p: EditPoint| coordinate_across(across_axis(along), p);
    let b = outline_bounds(path)?;
    let probe =
        if along == Axis::X { Line::new((b.x0 - 1.0, position), (b.x1 + 1.0, position)) } else { Line::new((position, b.y0 - 1.0), (position, b.y1 + 1.0)) };
    let mut extent: Option<(f64, f64)> = None;
    let mut add = |p: EditPoint| {
        if (across(p) - position).abs() <= ON_LINE {
            let v = on(p);
            extent = Some(extent.map_or((v, v), |(lo, hi)| (lo.min(v), hi.max(v))));
        }
    };
    for sub in &path.subpaths {
        let n = sub.knots.len();
        for knot in &sub.knots {
            add(point(knot.anchor));
        }
        let segments = if sub.closed { n } else { n.saturating_sub(1) };
        for i in 0..segments {
            let (a, c) = (&sub.knots[i], &sub.knots[(i + 1) % n]);
            let curve = CubicBez::new(point(a.anchor), point(a.out_ctrl), point(c.in_ctrl), point(c.anchor));
            for t in curve.extrema() {
                add(curve.eval(t));
            }
            for hit in PathSeg::Cubic(curve).intersect_line(probe) {
                add(probe.eval(hit.line_t));
            }
        }
    }
    extent
}

/// The layer whose path a Path Selection drag in progress moves: it is no snap target of that drag
/// (`snap_ui::moving_set`).
pub(crate) fn path_selection_moving_layer(app: &PhotocraftApp) -> Option<photocraft_doc::LayerId> {
    let d = app.canvas_tools.vector.path_selection.drag()?;
    if !d.owner.as_ref().is_some_and(|owner| owner.valid(app)) {
        return None;
    }
    match acting_path_ref(app)? {
        (PathRef::Layer(id), _) => Some(photocraft_doc::LayerId(id)),
        _ => None,
    }
}

/// Whether a Path Selection drag runs: it leaves the layers locked with Lock All (their own or a group's)
/// out of its snap targets (`snap_ui::build`), since #19817 keeps today's unsnapped move for locked
/// targets (#20769). The Move tool and the other drags still snap to them.
pub(crate) fn path_selection_skips_locked(app: &PhotocraftApp) -> bool {
    app.canvas_tools.vector.path_selection.drag().is_some_and(|d| d.owner.as_ref().is_some_and(|owner| owner.valid(app)))
}

pub(super) fn path_selection_readout(units: &Units, [dx, dy]: [f64; 2]) -> Vec<(Label, String)> {
    let x_arrow = if dx < 0.0 { "←" } else { "→" };
    let y_arrow = if dy < 0.0 { "↑" } else { "↓" };
    let pixels = |offset: f64| units.text(UnitKind::Pixels, offset.abs(), 1..=1);
    vec![(Label::from(x_arrow), pixels(dx)), (Label::from(y_arrow), pixels(dy))]
}

/// What Path Selection reports to its host: the pass's press and release, drained by the Vector
/// family's `drain`, which does the press work and the release command with the app.
#[derive(Clone, Debug)]
pub(crate) enum PathSelectionEvent {
    /// A press at the document point, with Shift held.
    Press { at: [f64; 2], shift: bool },
    /// The release: the drag from `start` to `end`, pulled `snap` further by View › Snap To, with the
    /// press-time owner `drain` set (none when no owner was set).
    /// `shift` is Shift as held at the press: an empty click then keeps the selected layers.
    /// `duplicate` for a press with ⌥ alone ([`duplicates`]).
    /// `locked`: ⇧ locked the move ([`path_selection_end`]); Align Edges then keeps a locked axis still.
    /// `dragged`: the pointer travelled a drag's distance at some point, even if it came back to the press.
    Release { start: [f64; 2], end: [f64; 2], snap: [f64; 2], shift: bool, locked: bool, owner: Option<super::VectorOwner>, duplicate: bool, dragged: bool },
    /// The press was cancelled (Esc, a window change) and gets no release: it has no effect, so what its press cleared
    /// ([`PathSelectionTool::press_restores`]) comes back.
    Cancel,
}

/// A Path Selection drag in progress.
#[derive(Clone, Debug)]
pub(crate) struct PathSelectionDrag {
    /// The selected tool at the press: Path Selection, or the shape, pen or anchor tool that lent it (#25464, #25463).
    pub tool: Tool,
    /// The press, in document points.
    pub start: [f64; 2],
    /// The pointer's last document point.
    pub last: [f64; 2],
    /// The modifiers held at the press; the cursor keeps them for the drag.
    pub mods: craft::keymap::Mods,
    /// Whether Shift is held now, during the drag.
    pub shift: bool,
    /// Whether the press landed on a component selected before it; only that drag ⇧ constrains.
    pub on_selected: bool,
    /// What the press targeted; a drag whose owner is no longer valid shows and commits nothing.
    pub owner: Option<super::VectorOwner>,
    /// How far View › Snap To pulls the path at `last`, added to the pointer's travel (#19817).
    pub snap: [f64; 2],
    /// Whether the pointer has been a drag's distance from the press ([`path_selection_offset`]) since it, so a release
    /// back at the press is still no click.
    pub dragged: bool,
}

impl PathSelectionDrag {
    /// Whether ⇧ locks the move ([`path_selection_end`]). A locked move takes no View › Snap To
    /// pull (#19817), which would take it off its axis or 45° line.
    fn locked(&self) -> bool {
        self.shift && !self.mods.shift && self.on_selected
    }
}

/// The state of the Path Selection tool (A), kept across passes: the drag in progress and the
/// events the pass reports. [`PathSelectionPass`] runs it.
#[derive(Default)]
pub(crate) struct PathSelectionTool {
    drag: Option<PathSelectionDrag>,
    events: Vec<PathSelectionEvent>,
    /// Whether the last press, if it ends as a click, deselects the active shape's path (#27735). Kept here and not on the
    /// drag, which is gone when the press and its release come in one pass.
    pub(super) press_deselects: bool,
    /// The deselected path ([`shape_path_unselected`]) a press on the active shape's own shape cleared, with the
    /// component selection from before that press, to put back if the press is cancelled (#27735). Dropped by the release.
    pub(super) press_restores: Option<(crate::direct_select::Owner, crate::direct_select::DirectSelection)>,
}

impl PathSelectionTool {
    /// The drag in progress.
    pub(super) fn drag(&self) -> Option<&PathSelectionDrag> {
        self.drag.as_ref()
    }

    /// Records what the press targeted. The Vector family's `drain` calls it after a `Press` event,
    /// as capturing the owner needs the app.
    // PLAN: tools-w33's `drain` calls `owned_by(VectorOwner::capture(app))` after the Press work
    pub(crate) fn owned_by(&mut self, owner: super::VectorOwner) {
        if let Some(d) = &mut self.drag {
            d.owner = Some(owner);
        }
    }

    /// Records whether the press landed on a component selected before it. The Vector family's
    /// `drain` calls it after a `Press` event, with what `path_components::press` returned.
    pub(crate) fn pressed_on_selected(&mut self, yes: bool) {
        if let Some(d) = &mut self.drag {
            d.on_selected = yes;
        }
    }

    /// Drops a drag that began while another tool than `tool` was selected. A tool picked during the drag gets the rest
    /// of the gesture, so this one never sees its release; left behind, it would take over the next drag.
    pub(super) fn end_for_other_tool(&mut self, tool: Tool) {
        self.drag.take_if(|drag| drag.tool != tool);
    }

    /// The pass's events, in order.
    pub(crate) fn take_events(&mut self) -> Vec<PathSelectionEvent> {
        std::mem::take(&mut self.events)
    }
}

/// The Path Selection tool for one pass: a press selects, a drag moves the selected path or
/// components, a release commits through [`path_selection_finish`]. Its cursor reads the app
/// through the pass's scope.
pub(crate) struct PathSelectionPass<'a> {
    pub(crate) scope: &'a crate::canvas::tools::ToolScope<'a>,
    pub(crate) tool: &'a mut PathSelectionTool,
}

fn doc_point(pointer: &craft::ui::canvas::ToolPointer, cx: &craft::ui::canvas::ToolContext<'_>) -> Option<[f64; 2]> {
    let p = cx.space()?.view.to_doc(pointer.pos);
    Some([p.x, p.y])
}

impl PathSelectionPass<'_> {
    /// How far View › Snap To pulls the drag's outline ([`snapped_outline`]) with the pointer at `end`
    /// ([`outline_snap`], which also hands the host its smart guides). Nothing for a click, an outline that does not
    /// snap or a drag whose owner changed.
    fn snap_at(&self, drag: &PathSelectionDrag, end: [f64; 2], cx: &mut craft::ui::canvas::ToolContext<'_>) -> [f64; 2] {
        if drag.locked() || path_selection_offset(drag.start, end).is_none() {
            return [0.0; 2];
        }
        let travel = craft::behavior::kurbo::Vec2::new(end[0] - drag.start[0], end[1] - drag.start[1]);
        let pull = self.scope.with_app(|app| {
            if !drag.owner.as_ref().is_some_and(|owner| owner.valid(app)) {
                return craft::behavior::kurbo::Vec2::ZERO;
            }
            let Some((outline, path, shape)) = snapped_outline(app) else { return craft::behavior::kurbo::Vec2::ZERO };
            outline_snap(app, cx, path, outline + travel, travel, shape)
        });
        if pull.x.is_finite() && pull.y.is_finite() { [pull.x, pull.y] } else { [0.0; 2] }
    }

    fn show_drag_readout(&self, drag: &PathSelectionDrag, cx: &mut craft::ui::canvas::ToolContext<'_>) {
        let Some(offset) = path_selection_drag_offset(drag) else { return };
        // The distance the release moves the path: Align Edges can adjust it (#13279).
        let moved = self.scope.with_app(|app| {
            if !drag.owner.as_ref().is_some_and(|owner| owner.valid(app)) {
                return None;
            }
            // An Alt-drag copies the components by the pointer's travel (#13280), as the preview shows them.
            if duplicates(drag.mods) && duplicates_on_release(app, drag.start, offset) {
                return Some(offset);
            }
            // With nothing targeted, the release selects the shape under the press and moves that one: the same pick,
            // so Select: Active Layers skips the unselected shapes here too.
            let target = acting_path_ref(app).or_else(|| {
                let st = app.session.active()?;
                let tol = crate::path_components::press_tolerance(app);
                let layer = path_selection_pick(app, drag.start, tol)?;
                match &st.doc.layer(layer)?.content {
                    LayerContent::Shape(sh) => Some((PathRef::Layer(layer.0), &sh.path)),
                    _ => None,
                }
            });
            let target = target.filter(|(target, _)| crate::direct_select::writable(app, target))?;
            Some(aligned_offset_on(app, Some(target), offset, drag.locked()))
        });
        if let Some(offset) = moved {
            cx.readout(path_selection_readout(&cx.units(), offset));
        }
    }
}

impl craft::ui::canvas::CanvasTool for PathSelectionPass<'_> {
    fn each_pass(&mut self, cx: &mut craft::ui::canvas::ToolContext<'_>) {
        // The lock can change on a modifier-only pass; update the readout without waiting for pointer travel.
        let lock_changed = if let Some(drag) = &mut self.tool.drag {
            let was_locked = drag.locked();
            drag.shift = cx.mods.shift;
            was_locked != drag.locked()
        } else {
            false
        };
        if lock_changed && let Some(drag) = &self.tool.drag {
            self.show_drag_readout(drag, cx);
        }
        if cx.gesture_id().is_some()
            && let Some(owner) = self.tool.drag.as_ref().and_then(|drag| drag.owner.as_ref())
            && !self.scope.with_app(|app| owner.valid(app))
        {
            // A stationary gesture can keep its last readout in the host. Clear its rows if its owner changed.
            cx.readout(Vec::new());
        }
    }

    fn press(&mut self, pointer: &craft::ui::canvas::ToolPointer, cx: &mut craft::ui::canvas::ToolContext<'_>) -> craft::ui::canvas::ToolAction {
        let Some(at) = doc_point(pointer, cx) else { return craft::ui::canvas::ToolAction::Ignored };
        self.tool.drag = Some(PathSelectionDrag {
            tool: self.scope.with_app(|app| app.ui.tool),
            start: at,
            last: at,
            mods: pointer.mods,
            shift: pointer.mods.shift,
            on_selected: false,
            owner: None,
            snap: [0.0; 2],
            dragged: false,
        });
        self.tool.events.push(PathSelectionEvent::Press { at, shift: pointer.mods.shift });
        craft::ui::canvas::ToolAction::Claimed
    }

    fn drag(&mut self, pointer: &craft::ui::canvas::ToolPointer, cx: &mut craft::ui::canvas::ToolContext<'_>) {
        if let (Some(d), Some(at)) = (&mut self.tool.drag, doc_point(pointer, cx)) {
            d.last = at;
            d.shift = pointer.mods.shift;
            d.dragged |= path_selection_offset(d.start, at).is_some();
        }
        if let Some(d) = &self.tool.drag {
            // The snap follows where the drag ends, as the live outline and the release do (a ⇧ press on a selected
            // component ends where it started, so nothing pulls).
            let snap = self.snap_at(d, path_selection_end(d, d.last), cx);
            if let Some(d) = &mut self.tool.drag {
                d.snap = snap;
            }
        }
        if let Some(d) = &self.tool.drag {
            self.show_drag_readout(d, cx);
        }
    }

    fn release(&mut self, pointer: &craft::ui::canvas::ToolPointer, cx: &mut craft::ui::canvas::ToolContext<'_>) {
        let Some(mut d) = self.tool.drag.take() else { return };
        d.shift = pointer.mods.shift;
        let end = path_selection_end(&d, doc_point(pointer, cx).unwrap_or(d.last));
        let snap = self.snap_at(&d, end, cx);
        let locked = d.locked();
        let dragged = d.dragged || path_selection_offset(d.start, end).is_some();
        self.tool.events.push(PathSelectionEvent::Release {
            start: d.start,
            end,
            snap,
            shift: d.mods.shift,
            locked,
            owner: d.owner,
            duplicate: duplicates(d.mods),
            dragged,
        });
    }

    fn cancel(&mut self, _reason: craft::behavior::CancelReason, _cx: &mut craft::ui::canvas::ToolContext<'_>) {
        if self.tool.drag.take().is_some() {
            self.tool.events.push(PathSelectionEvent::Cancel);
        }
    }

    /// #13287: with components of the saved path targeted in the Paths panel selected, a bare Enter deselects the
    /// components and also untargets the path (its row and outline go), with no History step. With no component of
    /// that path selected, or a modifier held, Enter passes on. Esc is the window's idle Esc (`shortcuts::escape_keys`),
    /// after its pixel deselect. The arrow keys nudge the selected components ([`path_selection_nudge`], #10920).
    fn key(&mut self, key: &craft::ui::canvas::ToolKey, cx: &mut craft::ui::canvas::ToolContext<'_>) -> bool {
        if self.tool.drag.is_some() {
            return false;
        }
        if let craft::ui::canvas::ToolKey::Nudge { direction, mods, .. } = key {
            let (direction, mods, now) = ([f64::from(direction.x), f64::from(direction.y)], *mods, cx.time);
            return self.scope.with_app(|app| path_selection_nudge(app, direction, mods, now));
        }
        if !matches!(key, craft::ui::canvas::ToolKey::Submit) || cx.mods != craft::keymap::Mods::NONE {
            return false;
        }
        self.scope.with_app(|app| {
            if !saved_path_components_selected(app) {
                return false;
            }
            // Enter also untargets the targeted saved path; components of another selected path are only deselected.
            let on_target = matches!(crate::path_components::selected(app), Some((PathRef::Saved(i), ..)) if target_saved_path_selected(app, i));
            crate::path_components::deselect_components(app);
            if on_target && let Some(name) = app.ui.selected_path.clone() {
                deselect_loaded_path(app, &name);
            }
            true
        })
    }

    fn command_form(&self) -> craft::ui::canvas::ToolPath {
        craft::ui::canvas::ToolPath::Command("the Paths panel and Edit › Transform Path")
    }

    // The moved path shows through the overlay (`show_paths`), so the tool paints nothing.
    fn paint(&self, _draw: &craft::ui::primitives::Draw<'_>, _cx: &craft::ui::canvas::ToolContext<'_>) {}

    /// `cursor_policy::path_selection_cursor`, with the press's modifiers and point while a drag runs.
    fn cursor(&self, cx: &craft::ui::canvas::ToolContext<'_>) -> craft::behavior::Cursor {
        let (mods, at) = match &self.tool.drag {
            Some(d) => (d.mods, Some(d.start)),
            None => (cx.mods, cx.pointer.as_ref().and_then(|p| doc_point(p, cx))),
        };
        self.scope.with_app(|app| crate::canvas::cursor_policy::path_selection_cursor(app, mods, at, cx.precise()))
    }
}

/// Where Path Selection drag `d` ends for the pointer at `end`, for its live outline and its
/// release alike. ⇧ pressed after the press locks the move to the nearer of the axis point, which
/// keeps the longer leg, and the 45° point, which keeps the shorter one: the reference application
/// moves (+60,+25) by (60,0) and (+60,+50) by (50,50) (#13285). Where it switches between them is
/// not measured, nor is ⇧ let go again (the drag then moves freely, as before). ⇧ held at the
/// press on a component selected before it still adds or removes components
/// (`path_components::press`), but its drag moves nothing, as in the reference application (#13707):
/// the drag ends where it started, so the release is a click and adds no History step. A drag that
/// did not start on a component selected before the press is not measured and moves freely, as before.
pub(crate) fn path_selection_end(d: &PathSelectionDrag, end: [f64; 2]) -> [f64; 2] {
    if d.mods.shift && d.on_selected {
        return d.start;
    }
    if !d.locked() {
        return end;
    }
    let (dx, dy) = (end[0] - d.start[0], end[1] - d.start[1]);
    let (long, short) = (dx.abs().max(dy.abs()), dx.abs().min(dy.abs()));
    let [dx, dy] = if long < 2.0 * short {
        [short.copysign(dx), short.copysign(dy)]
    } else if dx.abs() >= dy.abs() {
        [dx, 0.0]
    } else {
        [0.0, dy]
    };
    [d.start[0] + dx, d.start[1] + dy]
}

/// The path a Path Selection drag in progress shows moved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MovedPath {
    Work,
    /// The saved path selected in the Paths panel.
    Saved,
    /// Another saved path selected with it (#29911), by its index in the document: a drag of it moves it, not the target.
    Selected(usize),
    /// The path of the shape layer being dragged.
    Shape(u64),
    /// The targeted vector mask of the layer, during an ⌥-drag that copies its components (#13280). A plain drag keeps
    /// the mask's stationary outline.
    Mask(u64),
}

/// Match the outline and readout, including whole-pixel rounding and the lock's disabled snap pull.
fn path_selection_drag_offset(drag: &PathSelectionDrag) -> Option<[f64; 2]> {
    let snap = if drag.locked() { [0.0; 2] } else { drag.snap };
    snapped_offset(drag.start, path_selection_end(drag, drag.last), snap).filter(|offset| offset.iter().all(|v| v.is_finite()))
}

/// The outline of a Path Selection drag, moved to the offset used by [`path_selection_finish`].
/// The preview never edits the document. A vector mask keeps its ordinary outline during a plain drag; an ⌥-drag shows
/// its copies.
pub(crate) fn path_selection_preview(app: &PhotocraftApp, doc: &Document) -> Option<(MovedPath, Path)> {
    let d = app.canvas_tools.vector.path_selection.drag().filter(|d| d.owner.as_ref().is_some_and(|o| o.valid(app)))?;
    if app.session.active().is_none_or(|st| st.doc.id != doc.id) {
        return None;
    }
    let [dx, dy] = path_selection_drag_offset(d)?;
    if duplicates(d.mods)
        && let Some((r, path)) = crate::path_components::duplicated_selected(app, [dx, dy])
    {
        // The copies of every selected component are what the release appends, so they all show (#13280).
        return Some((preview_kind(app, doc, r, &path, true)?, path));
    }
    if duplicates(d.mods)
        && target_path(app).is_none()
        && let Some(id) = path_selection_pick(app, d.start, crate::path_components::press_tolerance(app))
        && let Some(LayerContent::Shape(shape)) = doc.layer(id).map(|layer| &layer.content)
    {
        // With no path targeted the release selects the shape under the press and copies its component there, so the
        // preview shows that copy already (CodeRabbit on #22587).
        let path = crate::path_components::duplicated_at(PathRef::Layer(id.0), &shape.path, d.start, crate::path_components::press_tolerance(app), [dx, dy])?;
        return Some((preview_kind(app, doc, PathRef::Layer(id.0), &path, true)?, path));
    }
    if let Some((r, path)) = crate::path_components::moved_selected(app, [dx, dy]) {
        return Some((preview_kind(app, doc, r, &path, false)?, path));
    }
    let (target, path) = acting_path(app)?;
    let moved = preview_kind(app, doc, target, &path, false)?;
    // The preview lands where the release will (#13279).
    let [dx, dy] = aligned_offset(app, [dx, dy], d.locked());
    Some((moved, path.transform(&Affine::translate(dx, dy))))
}

/// What the preview of `path` moves. A move of several selected components of one shape layer shows its original
/// outline; `duplicate` (an ⌥-drag, whose preview holds the sources and their copies) shows them all.
fn preview_kind(app: &PhotocraftApp, doc: &Document, target: PathRef, path: &Path, duplicate: bool) -> Option<MovedPath> {
    match target {
        PathRef::Work => Some(MovedPath::Work),
        PathRef::Saved(i) => {
            Some(if selected_saved_path_index(app).is_some_and(|(target, _)| target == i) { MovedPath::Saved } else { MovedPath::Selected(i) })
        }
        PathRef::Layer(id) => {
            let layer = doc.layer(photocraft_doc::LayerId(id))?;
            if !crate::direct_select::writable(app, &target) {
                return None;
            }
            if !matches!(&layer.content, LayerContent::Shape(_)) {
                // A targeted vector mask shows its copies during an ⌥-drag; a plain drag keeps its outline still.
                return (duplicate && targeted_vector_mask_id(app) == Some(id)).then_some(MovedPath::Mask(id));
            }
            let selection = &app.ui.direct_selection;
            if !duplicate && selection.target == Some(target) && path.subpaths.len() > 1 {
                let components = path.components();
                let mut selected = components.iter().filter(|component| selection.anchors.iter().any(|[subpath, _]| component.contains(subpath)));
                if selected.nth(1).is_some() {
                    return None;
                }
            }
            Some(MovedPath::Shape(id))
        }
        PathRef::Pen | PathRef::TypePath(_) => None,
    }
}

/// `offset` adjusted so the Path Selection tool's move of the whole targeted shape layer leaves its painted box's left
/// and top edges (the fill, grown to the stroke's outer edge) on whole pixels, as the renderer rounds them, when that
/// layer has Align Edges on (#13279).
/// Anything else (another tool, a move of some of its components, a vector mask, a saved or work path, Align
/// Edges off) keeps `offset`, as before. Under the ⇧ lock (`locked`) only a moving axis lands on whole pixels: an axis
/// the lock holds still keeps its zero offset, so a horizontal move stays horizontal. A 45° diagonal lock (both axes
/// moving) keeps `offset` as is, so the move stays on the diagonal.
fn aligned_offset(app: &PhotocraftApp, offset: [f64; 2], locked: bool) -> [f64; 2] {
    aligned_offset_on(app, acting_path_ref(app), offset, locked)
}

/// [`aligned_offset`] for the move of `target`, which the release targets.
fn aligned_offset_on(app: &PhotocraftApp, target: Option<(PathRef, &Path)>, offset: [f64; 2], locked: bool) -> [f64; 2] {
    // Some but not all of the target's components selected: only those move (`path_components::move_selected`).
    let some_components = crate::path_components::moves_some(app);
    if app.ui.tool != Tool::PathSelection || targeted_vector_mask(app).is_some() || some_components {
        return offset;
    }
    // A drag that rounds to nothing leaves the shape where it is (CodeRabbit on #22806).
    if offset == [0.0; 2] {
        return offset;
    }
    let Some((crate::direct_select::PathRef::Layer(id), path)) = target else { return offset };
    let shape = app.session.active().and_then(|st| st.doc.layer(photocraft_doc::LayerId(id))).and_then(|l| match &l.content {
        LayerContent::Shape(sh) if sh.use_aligned_rendering => Some(sh),
        _ => None,
    });
    // Align Edges off, or an inverted path, which the renderer doesn't align either (`align_edges::aligned_path`): no
    // need to walk the outline on every drag frame.
    let Some(shape) = shape.filter(|_| !path.inverted) else { return offset };
    // The edges the renderer snaps: what the shape paints, its stroke's outer edge included (`align_edges`), so the
    // painted edge moves as far as the drag. A shape that paints nothing isn't aligned by the renderer either.
    let Some((x0, y0)) = photocraft_vector::align_edges::painted_box(path, shape, photocraft_vector::DEFAULT_TOLERANCE).map(|b| (b.0, b.1)) else {
        return offset;
    };
    // A lock with both axes moving is the 45° diagonal: snapping each axis on its own would break the line, so the
    // move keeps its exact offset.
    if locked && offset[0] != 0.0 && offset[1] != 0.0 {
        return offset;
    }
    // As the renderer rounds: a half rounds up. An axis the ⇧ lock holds still keeps its zero offset.
    let snap = |edge: f64, d: f64| {
        if locked && d == 0.0 {
            return d;
        }
        let r = (edge + d + 0.5).floor() - edge;
        if r.is_finite() { r } else { d }
    };
    [snap(x0, offset[0]), snap(y0, offset[1])]
}

/// Selects the layer a Path Selection or Direct Selection click picked. With Select: Active Layers a pick of one of several selected layers
/// makes it the active layer and keeps the others selected, so their shapes stay pickable (#13272); otherwise it
/// becomes the only selected layer.
pub(crate) fn select_picked_layer(app: &mut PhotocraftApp, id: photocraft_doc::LayerId) {
    let keep = !app.ui.tool_options.path_select_all_layers
        && app.session.active().is_some_and(|st| st.selected_layers().len() > 1 && st.selected_layers().contains(&id));
    let _ = app.run("layer.select", if keep { json!({"layer": id.0, "mode": "add"}) } else { json!({"layer": id.0}) });
}

/// The shape under a press of the Path Selection another tool lends becomes the one the press acts on, unless the press
/// is on a component of the path already targeted: its layer is selected now, so the drag previews and moves the pressed
/// component alone whichever layer was active (#25464). A locked shape has nothing to move, so it changes no target.
pub(super) fn target_pressed_shape(app: &mut PhotocraftApp, at: [f64; 2], tol: f64) {
    if crate::path_components::on_target(app, at, tol) {
        return;
    }
    if let Some(id) = path_selection_pick(app, at, tol)
        && let Some(LayerContent::Shape(shape)) = app.session.active().and_then(|st| st.doc.layer(id)).map(|layer| &layer.content)
        && crate::path_components::lands_on(PathRef::Layer(id.0), &shape.path, at, tol)
        && crate::direct_select::writable(app, &PathRef::Layer(id.0))
    {
        app.ui.selected_path = None;
        select_picked_layer(app, id);
    }
}

pub fn path_selection_finish(app: &mut PhotocraftApp, start: [f64; 2], end: [f64; 2]) {
    path_selection_finish_snapped(app, start, end, [0.0; 2], false, false, false);
}

/// Whether a Path Selection drag pressed with `mods` duplicates what it drags (#13280): ⌥ alone.
/// ⌥ with ⇧, ⌘ or Ctrl was not measured and moves as before.
pub(super) fn duplicates(mods: craft::keymap::Mods) -> bool {
    mods.alt && !mods.shift && !mods.cmd && !mods.ctrl
}

/// Whether an Alt-drag pressed at `start` copies components when released, as [`path_selection_preview`] shows: the
/// selected components, or with no path targeted the component of the shape under the press. A locked shape, or a press
/// on the shape off every component (an open subpath's inside, a rounded corner), copies nothing: the release moves it,
/// or leaves it, instead.
fn duplicates_on_release(app: &PhotocraftApp, start: [f64; 2], offset: [f64; 2]) -> bool {
    if crate::path_components::duplicated_selected(app, offset).is_some() {
        return true;
    }
    let Some(st) = app.session.active() else { return false };
    let tol = crate::path_components::press_tolerance(app);
    target_path(app).is_none()
        && path_selection_pick(app, start, tol).is_some_and(|id| match st.doc.layer(id).map(|layer| &layer.content) {
            Some(LayerContent::Shape(shape)) => {
                crate::direct_select::writable(app, &PathRef::Layer(id.0))
                    && crate::path_components::duplicated_at(PathRef::Layer(id.0), &shape.path, start, tol, offset).is_some()
            }
            _ => false,
        })
}

/// [`path_selection_finish`] for a drag View › Snap To pulled `snap` further than the pointer went (#19817), and for a
/// press with Shift held (`shift`), whose empty click keeps the selected layers. With `duplicate` (an ⌥-drag), copies
/// of the selected components move instead, or of the component under `start` when none is selected (#13280).
/// `locked`: ⇧ locked the move, so Align Edges keeps the locked axis still ([`aligned_offset`]).
pub(super) fn path_selection_finish_snapped(
    app: &mut PhotocraftApp,
    start: [f64; 2],
    end: [f64; 2],
    snap: [f64; 2],
    shift: bool,
    locked: bool,
    duplicate: bool,
) {
    let tol = 6.0 / f64::from(app.point_zoom().max(0.01));
    let Some([dx, dy]) = snapped_offset(start, end, snap) else {
        // A lent press on a component already selected its layer, and a component of the targeted path comes before a
        // shape there (`target_pressed_shape`).
        if app.ui.direct_selection.lent {
            return;
        }
        match path_selection_pick(app, start, tol) {
            Some(id) => select_picked_layer(app, id),
            // With Select: All Layers a click on empty canvas, off every shape and path component, also deselects
            // every layer; with Active Layers, or with Shift held, it keeps them (#13272).
            None if app.ui.tool_options.path_select_all_layers
                && !shift
                && !crate::path_components::over_component(app, start)
                && app.session.active().is_some_and(|st| !st.selected_layers().is_empty()) =>
            {
                let _ = app.run("select.deselectLayers", json!({}));
            }
            None => {}
        }
        return;
    };
    if target_path(app).is_none()
        && let Some(id) = path_selection_pick(app, start, tol)
    {
        select_picked_layer(app, id);
    }
    // A snap that pulls the path back to where it started moves nothing, so it leaves no History step.
    if snap != [0.0; 2] && dx == 0.0 && dy == 0.0 {
        return;
    }
    if duplicate {
        // A press that selected the shape layer above has not picked its component yet.
        if crate::path_components::selected(app).is_none() {
            crate::path_components::press(app, start, false);
        }
        if let Some(r) = crate::path_components::duplicate_selected(app, [dx, dy]) {
            if let Err(e) = r {
                app.ui.status = e;
                app.ui.status_error = true;
            }
            return;
        }
    }
    // Path Selection with Align Edges on the moved shape layer: its edges land on whole pixels
    // (#13279). A move that rounds back to the start leaves no History step either.
    let aligned = aligned_offset(app, [dx, dy], locked);
    if aligned == [0.0; 2] {
        return;
    }
    let [dx, dy] = aligned;
    // Selected components move on their own (`path_components`); with none, the whole path.
    if let Some(r) = crate::path_components::move_selected(app, [dx, dy]) {
        if let Err(e) = r {
            app.ui.status = e;
            app.ui.status_error = true;
        }
        return;
    }
    let Some((_, id, params)) = whole_path_move(app, [dx, dy], true) else { return };
    // Components selected on it (all of them): the move keeps them selected, so the next drag acts alike.
    let selection = crate::path_components::selected(app).is_some().then(|| std::mem::take(&mut app.ui.direct_selection));
    let moved = app.run(id, params);
    if let Some(selection) = selection {
        crate::path_components::keep_selection_after_move(app, selection, moved.is_ok());
    }
}

/// The path Path Selection edits ([`acting_path`]: the target path, or the selected path its selection is on) and the
/// command that moves all of it by `d`; a `drag` (not an arrow-key nudge) records the reference's "Drag Paths" step
/// where it names one. `None` without such a path, and for a Type Path.
pub(super) fn whole_path_move(app: &PhotocraftApp, [dx, dy]: [f64; 2], drag: bool) -> Option<(PathRef, &'static str, Value)> {
    let (target, path) = acting_path(app)?;
    let moved_json = || photocraft_engine::vector_cmds::path_json(&path.transform(&Affine::translate(dx, dy)));
    let drag_name = drag && crate::path_components::drags_as_paths(app, target);
    match target {
        // The targeted vector mask's pixels move through its own command; a shape layer's through the shape's.
        PathRef::Layer(id) if targeted_vector_mask(app).is_some_and(|(mask, _)| mask == id) => {
            Some((target, "layer.vectorMask.edit", json!({"layer": id, "path": moved_json()})))
        }
        PathRef::Layer(id) => {
            let mut params = json!({"layer": id, "move": [dx, dy]});
            if drag_name {
                params["stepName"] = json!(crate::path_components::DRAG_PATHS);
            }
            Some((target, "shape.edit", params))
        }
        PathRef::Work | PathRef::Saved(_) => {
            let mut params = target.params(app);
            params["path"] = moved_json();
            if drag_name {
                params["historyName"] = json!(crate::path_components::DRAG_PATHS);
            }
            Some((target, "path.set", params))
        }
        PathRef::TypePath(_) | PathRef::Pen => None,
    }
}

/// Path Selection's arrow keys (#10920), as in Photoshop: with components selected on the path it
/// edits, an arrow moves what a drag would, 1 px (⇧ 10 px) along the arrow, through the same
/// command: the selected components, or the whole path with all of them selected, which keeps a
/// live rectangle or ellipse live. A run of nudges of the same components is one History state
/// (`nudge_bundle`) and they stay selected. `direction` is the arrow's unit screen vector and `now`
/// the egui time of the press. Not Path Selection's (false) with no component selected there,
/// during a transform or text edit, or with ⌘, Ctrl or ⌥ held.
fn path_selection_nudge(app: &mut PhotocraftApp, direction: [f64; 2], mods: craft::keymap::Mods, now: f64) -> bool {
    if app.ui.tool != Tool::PathSelection || app.ui.transform.is_some() || app.ui.text_edit.is_some() || mods.cmd || mods.ctrl || mods.alt {
        return false;
    }
    let step = if mods.shift { 10.0 } else { 1.0 };
    let d = direction.map(|v| v.round() * step);
    if d.iter().any(|v| !v.is_finite()) || d == [0.0, 0.0] {
        return false;
    }
    let Some((r, _, heads)) = crate::path_components::selected(app) else { return false };
    app.nudge_bundle.now = now;
    // Nudges of other components, or of another path, are another run.
    let what = format!("path components:{}:{heads:?}", r.key());
    let nudge = |app: &mut PhotocraftApp, id: &str, params: Value| crate::nudge_bundle::run(app, &what, id, params);
    let moved = match crate::path_components::move_selected_with(app, d, nudge) {
        Some(moved) => moved,
        None => match whole_path_move(app, d, false) {
            Some((target, id, params)) if target == r => crate::path_components::run_move(app, r, |app| nudge(app, id, params)),
            _ => return false,
        },
    };
    if let Err(e) = moved {
        app.ui.status = e;
        app.ui.status_error = true;
    }
    true
}

#[cfg(test)]
#[path = "../path_selection_shift_constrain_tests.rs"]
mod path_selection_shift_constrain_tests;
