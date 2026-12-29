//! The canvas's snapping data: View › Snap To and the document as the canvas `Snap` (cw.C16).
//!
//! [`snap`] gives the canvas the targets and options; the canvas sets the tolerance and the
//! tools snap through it. The tool host reports the lines that snapped and draws them. The
//! targets are cached because the canvas compares `Snap` by `Arc::ptr_eq`: a new `Arc` each
//! pass would count as a changed canvas input every pass.

use std::sync::Arc;

use craft::behavior::Axis;
use craft::behavior::geometry::{SnapAnchor, SnapKind, SnapOptions, SnapTarget, SnapTargets};
use craft::behavior::kurbo::{Point, Rect, Vec2};
use craft::draw::geometry::shape::BoxPixels;
use craft::imaging::ui::select::SelectPhase;
use craft::ui::canvas::{Snap, ToolHost};
use craft::ui::style::DataColor;
use egui::Color32;
use photocraft_doc::{DocId, Document, Layer, LayerContent, LayerId};
use photocraft_engine::layer_multi_cmds::move_targets;
use photocraft_engine::prefs::GuidesGridAndSlices;
use photocraft_engine::snap::{PointTypeGuides, layer_rect, point_type_guides, stroked_path_rect, target_rect_of};
use photocraft_engine::transform_cmds::{transform_bounds, whole_layer_bounds};

use crate::PhotocraftApp;
use crate::app::doc_queries::MovingLayers;
use crate::canvas::document_windows;
use crate::canvas::rulers::GuideKinds;
use crate::state::Tool;

/// What the cached targets were built from.
#[derive(PartialEq)]
struct Key {
    doc: DocId,
    revision: u64,
    options: SnapOptions,
    exclude: Vec<LayerId>,
    /// The grid step's bits: the preferences change it without a document edit.
    grid: Option<[u64; 2]>,
    /// Which font data the point-type targets could use, independent of document edits.
    fonts: Option<(u64, bool)>,
    /// Where the other artboards repeat a live drag's start position (see [`board_points`]).
    points: Vec<Point>,
    /// Whether the layers are neighbours for equal spacing, to mark and to pull to (see [`spaces_equally`]).
    equal_gaps: bool,
    /// Whether the dragged groups' layers pull to where they started (see [`pulls_to_group_start`]).
    group_start: bool,
    /// Whether the slices' edges are targets (see [`snaps_to_slices`]).
    slices: bool,
    /// The stored slice a Slice Select drag moves, left out of the slice targets (see [`dragged_slice`]).
    skip_slice: Option<u32>,
    /// Whether the artboards are the only layer targets (see [`boards_only`]).
    boards_only: bool,
    /// A Path Selection drag leaves locked layers out (#20769); `build` checks the locks.
    skip_locked: bool,
    /// The active artboard and Show Inactive Artboard Guides: they decide which guides are drawn, and only those pull
    /// (#27081). Neither changes the document.
    guide_rule: (Option<LayerId>, bool),
    /// Selected pixels move, which snap to no other layer (see [`Scope::floating`]).
    floating: bool,
    /// Which kinds of guide are targets: the View › Show flags change them without a document edit (#26787).
    guide_kinds: GuideKinds,
}

/// The last built targets, kept at `PhotocraftApp::snap_cache`.
pub(crate) struct SnapCache {
    key: Key,
    targets: Arc<SnapTargets>,
}

/// Whether the Move tool owns the drag or would accept a press at the current modifiers.
fn moves_as_move_tool(app: &PhotocraftApp) -> bool {
    if app.ui.tool == Tool::Move {
        return true;
    }
    let mods = craft::ui::runtime::pointer::mods(app.ctx());
    if app.ui.tool == Tool::RotateView {
        // The host latches a stand-in press, even after Command is released.
        return app.canvas_tools.mover.has_active_press() || (mods.cmd && !mods.alt && app.ui.transform.is_none());
    }
    if app.ui.tool == Tool::PerspectiveCrop {
        let idle = crate::perspective_crop_ui::hands_command_to_move(&app.canvas_tools.perspective);
        return app.canvas_tools.mover.has_active_press() || (idle && mods.cmd && !mods.alt && app.ui.transform.is_none());
    }
    // A stand-in press keeps the drag after Command is let go, so it still decides what the drag moves.
    (mods.cmd || app.canvas_tools.mover.has_active_press()) && crate::canvas::tools::command_stand_in_now(app)
}

fn moving_pixels(app: &PhotocraftApp) -> Option<bool> {
    // A guide drag moves no layer, so the selected layers are targets for it as the other layers are.
    (!app.guide_dragging && moves_as_move_tool(app))
        .then(|| app.canvas_tools.mover.drag_moves_selection().unwrap_or_else(|| crate::move_ui::moves_selected_pixels_with(app, Tool::Move)))
}

/// The selected pixels move with the drag, so the selection is not a place to snap to (#6290).
fn selection_moves(app: &PhotocraftApp, moving_pixels: bool) -> bool {
    let transform = app.ui.transform.as_ref().is_some_and(|t| crate::transform_tool::moves_selection(app, t));
    moving_pixels || transform || app.move_mods.takes_selection()
}

/// The layers a drag moves or resizes: they are not targets. The selected layers when the Move tool drags and,
/// unless selected pixels float, what it moves whole (the layers linked to them and everything inside a group;
/// where a group's layers started comes from [`start_boxes`] instead), the type layer being edited (a paragraph-box handle drag
/// does not snap to the text it resizes, #6819), the layers of the open Free Transform and the shape layers the shape
/// scale box or a corner widget is pressing, the empty frame the Frame tool moves (#13871) and the shape layer whose
/// path a Path Selection drag moves (#19817). That drag also leaves locked layers out, through `skip_locked`.
pub(crate) fn moving_set(app: &PhotocraftApp) -> Vec<LayerId> {
    moving_set_for(app, moving_pixels(app))
}

fn moving_set_for(app: &PhotocraftApp, moving_pixels: Option<bool>) -> Vec<LayerId> {
    let mut set = Vec::new();
    if let Some(moving_pixels) = moving_pixels
        && let Some(st) = app.session.active()
    {
        let moving = app.doc_queries.moving(&app.session, st, || {
            let selected = st.selected_layers();
            let whole = crate::move_ui::with_descendants(&st.doc, &move_targets(&st.doc, selected));
            MovingLayers { selected: selected.into(), whole: whole.into() }
        });
        // Selected pixels float off the selected layers alone (a floating piece never snaps to its own layer), so
        // the layers linked to them stay put and stay targets.
        if !moving_pixels {
            set.extend_from_slice(&moving.whole);
        }
        set.extend_from_slice(&moving.selected);
    }
    if let Some(edit) = app.ui.text_edit.as_ref() {
        set.push(LayerId(edit.layer));
    }
    if let Some(t) = app.ui.transform.as_ref() {
        set.extend(crate::transform_tool::moving_layers(t));
    }
    set.extend(crate::shape_controls::pressed_layers(app));
    // An empty frame the Frame tool moves doesn't snap to its own starting edges (#13871).
    if let Some(id) = app.ui.frame_tool.moving {
        set.push(LayerId(id));
    }
    // Nor does a shape whose path Path Selection drags (#19817).
    set.extend(crate::vector_ui::path_selection_moving_layer(app));
    set
}

/// A marquee being drawn is not pulled to the selection there is, whatever View › Snap To says: a box ends where the
/// pointer is (#28094), and a Single Row or Single Column click selects the line under the pointer, not the one beside
/// it (#18173). A press inside the selection and the selection drag already leave the selection out. A guide dragged
/// from the ruler and an open Free Transform are not the box marquees' own drag. With Command held the press goes to
/// the Move stand-in, whose layer move snaps to the selection as the Move tool's does. The press decides for its whole
/// gesture: Command pressed during a drag leaves the release with the marquee, so the selection stays out until it ends.
fn draws_marquee(app: &PhotocraftApp) -> bool {
    let marquee = match app.ui.tool {
        Tool::SingleRowMarquee | Tool::SingleColumnMarquee => true,
        Tool::RectMarquee | Tool::EllipseMarquee => !app.guide_dragging && app.ui.transform.is_none(),
        _ => false,
    };
    if !marquee || app.canvas_tools.mover.has_active_press() {
        return false;
    }
    app.canvas_tools.selection.marquee.phase() != SelectPhase::Idle || !moves_as_move_tool(app)
}

/// Whether document `idx`'s targets leave out the layers locked with Lock All: a Path Selection drag on the active
/// document does (#20769). `build` checks the locks in its layer walk, so a cache hit walks nothing.
fn skip_locked(app: &PhotocraftApp, idx: usize) -> bool {
    app.session.active_index() == Some(idx) && crate::vector_ui::path_selection_skips_locked(app)
}

/// What a Move-tool drag lines up with of the place it started from.
#[derive(Clone, Copy, PartialEq)]
enum StartDrag {
    /// One layer that is not a group, or one artboard: its own box, which only marks (#28344).
    Layer(LayerId),
    /// Groups: the boxes of the layers in them, which also pull with Snap on (#28346).
    Groups,
    /// Several layers without a group: the box of each, which only marks (their pull is not settled, #28346).
    Layers,
}

/// The zoom of the view a drag runs in: the front view's, or that of the active document's other view whose canvas has
/// the gesture. A press that also brings a floating window forward drags in it while another view is still the front one.
fn drag_zoom(app: &PhotocraftApp) -> f32 {
    let views = app.session.active().map(|st| document_windows::views_of(app, st.doc.id)).filter(|views| views.len() > 1).unwrap_or_default();
    let dragged = views
        .into_iter()
        .find(|key| document_windows::host_of(app, *key).is_some_and(|host| ToolHost::in_gesture(app.ctx(), host.canvas_id())))
        .and_then(|key| document_windows::view_of(app, key));
    dragged.map_or_else(|| app.current_zoom(), |view| view.zoom)
}

/// The [`StartDrag`] of a drag of the selected layers on a canvas at `zoom` (1 is 100 %). `None` for a tool other than
/// the Move tool, an open transform box, and what was not measured for a group or several layers: groups selected
/// together with layers, an artboard among several (one alone counts as a layer, by the board's rectangle, #28348),
/// layers that move along by a link only, zooms other than 100 %, and several layers without a group while a selection
/// cuts the box of a pixel layer among them (the dragged box is then smaller than the layers' union).
fn start_drag(app: &PhotocraftApp, zoom: f32) -> Option<StartDrag> {
    if app.ui.tool != Tool::Move || app.ui.transform.is_some() {
        return None;
    }
    let st = app.session.active()?;
    let selected = st.selected_layers();
    let moved = move_targets(&st.doc, selected);
    let is_group = |id: &LayerId| st.doc.layer(*id).is_some_and(|l| l.is_group());
    if let [only] = moved.as_slice()
        && (!is_group(only) || st.doc.layer(*only).is_some_and(|l| l.artboard().is_some()))
    {
        return Some(StartDrag::Layer(*only));
    }
    let measured = |id: &LayerId| selected.contains(id) && st.doc.layer(*id).is_some_and(|l| l.artboard().is_none());
    if moved.is_empty() || zoom != 1.0 || !moved.iter().all(measured) {
        return None;
    }
    let groups = moved.iter().filter(|id| is_group(id)).count();
    match groups {
        // A selection cuts the dragged box of a pixel layer to itself, but the start boxes are whole layers.
        0 if moved.iter().filter_map(|id| st.doc.layer(*id)).any(|l| transform_bounds(&st.doc, l) != whole_layer_bounds(&st.doc, l)) => None,
        0 => Some(StartDrag::Layers),
        n if n == moved.len() => Some(StartDrag::Groups),
        _ => None,
    }
}

/// No mask and no effects: the start position of other layers was measured only in part.
fn is_plain(layer: &Layer) -> bool {
    layer.mask.is_none() && layer.vector_mask.is_none() && layer.effects.items.is_empty()
}

/// The box of each shown layer in `moved`, those inside groups and nested groups one by one (#28346). A group's own box
/// is none of them. The Background, type and adjustment layers, and layers or groups in `moved` with a mask or effects,
/// are not measured and left out. Each is measured as the dragged box is: a stroked shape moved on its own by its path, one in a group with its
/// stroke (see [`snapping_rect`]).
fn start_boxes(doc: &Document, moved: &[LayerId]) -> Vec<[f64; 4]> {
    fn push(doc: &Document, layer: &Layer, in_group: bool, out: &mut Vec<[f64; 4]>) {
        if !layer.visible || !is_plain(layer) || doc.is_background(layer.id) || matches!(layer.content, LayerContent::Text(_) | LayerContent::Adjustment(_)) {
            return;
        }
        match layer.children() {
            Some(children) => children.iter().for_each(|child| push(doc, child, true, out)),
            None if in_group => out.extend(target_rect_of(doc, layer)),
            None => out.extend(stroked_path_rect(doc, layer).or_else(|| target_rect_of(doc, layer))),
        }
    }
    let mut out = Vec::new();
    for id in moved {
        // The groups around it may hide it.
        if doc.path_of(*id).is_some_and(|path| doc.shown_at(&path))
            && let Some(layer) = doc.layer(*id)
        {
            push(doc, layer, false, &mut out);
        }
    }
    out
}

/// Adds the edges and centres of the start box `rect` to `targets`, without making it an object that equal gaps are
/// measured to (not measured). `except` is the edge of the dragged box that does not meet the start's top.
fn add_start_box(targets: &mut SnapTargets, [x0, y0, x1, y1]: [f64; 4], except: Option<SnapAnchor>) {
    let (edge, center) = (SnapKind::LayerEdge, SnapKind::LayerCenter);
    for (along, position, kind, span, except) in [
        (Axis::Y, x0, edge, (y0, y1), None),
        (Axis::Y, x1, edge, (y0, y1), None),
        (Axis::Y, x0.midpoint(x1), center, (y0, y1), None),
        (Axis::X, y0, edge, (x0, x1), except),
        (Axis::X, y1, edge, (x0, x1), None),
        (Axis::X, y0.midpoint(y1), center, (x0, x1), None),
    ] {
        let mut target = SnapTarget::new(along, position, kind);
        target.span = Some(span);
        target.except = except;
        targets.add(target);
    }
}

/// What [`start_marks`] finds.
pub(crate) struct StartMarks {
    pub(crate) targets: SnapTargets,
    /// They are those of the one box the drag started from, not of the boxes of several layers.
    pub(crate) own_box: bool,
}

/// Where a Move-tool drag started, as targets that only mark: the Move tool draws the lines of an exact match itself.
/// `rect` is the box the drag started from. A single layer lines up with it but is never pulled there (#28344), so it
/// stays out of the targets that pull; an artboard does too, by the board's rectangle and not by its layers (#28348).
/// Groups and several layers line up with the start boxes of their layers instead, not with `rect`, their union
/// (#28346); with View › Snap on (`snap_on`) a group's are also targets that pull, which [`build`] adds. With Snap off a
/// single layer's marks are those measured for #28343: at 100 %, for a layer without a mask or effects that is neither
/// type nor the Background. A board's are measured under the same conditions only, with Snap on as well. `zoom` is the
/// zoom of the canvas the drag runs on, in the unit of [`PhotocraftApp::current_zoom`] (1 is 100 %): a second window of
/// the document has its own.
pub(crate) fn start_marks(app: &PhotocraftApp, rect: [f64; 4], snap_on: bool, zoom: f32) -> Option<StartMarks> {
    let st = app.session.active()?;
    let mut targets = SnapTargets::new().reach_past_spans();
    let drag = start_drag(app, zoom)?;
    match drag {
        StartDrag::Layer(only) => {
            let layer = st.doc.layer(only)?;
            let plain = is_plain(layer) && !matches!(layer.content, LayerContent::Text(_)) && !st.doc.is_background(only);
            if (layer.artboard().is_some() || !snap_on) && !(plain && zoom == 1.0) {
                return None;
            }
            // With Snap on the dragged box's bottom draws no line on the start's top (#25408); with Snap off it does (#28343).
            add_start_box(&mut targets, rect, snap_on.then_some(SnapAnchor::HighEdge));
        }
        StartDrag::Groups | StartDrag::Layers => {
            for start in start_boxes(&st.doc, &move_targets(&st.doc, st.selected_layers())) {
                add_start_box(&mut targets, start, None);
            }
        }
    }
    Some(StartMarks { targets, own_box: matches!(drag, StartDrag::Layer(_)) })
}

/// Whether the start boxes of the layers in the dragged groups pull (#28346): View › Snap on, whatever Smart Guides say.
fn pulls_to_group_start(app: &PhotocraftApp, options: &SnapOptions, floating: bool) -> bool {
    let group_selected = |st: &photocraft_engine::DocState| st.selected_layers().iter().any(|id| st.doc.layer(*id).is_some_and(|l| l.is_group()));
    // The cheap look at the selection first: this runs every pass.
    options.on
        && options.layers
        && !floating
        && !app.guide_dragging
        && app.session.active().is_some_and(group_selected)
        && start_drag(app, drag_zoom(app)) == Some(StartDrag::Groups)
}

/// Where the other artboards repeat `rect`, the box a Move-tool drag started from (#28347): in each shown board but the
/// dragged object's own, the box's top left corner measured from the board's top left and its bottom right corner
/// measured from the board's bottom right. Unlike the start position itself these also pull. Empty unless the Move tool
/// drags one layer or one group (by its union) that is in an artboard, with no transform box open. Several layers, type
/// layers, a dragged board and zooms other than 100 % are not measured and get none.
pub(crate) fn board_points(app: &PhotocraftApp, rect: [f64; 4]) -> Vec<Point> {
    let Some(st) = app.session.active().filter(|st| st.doc.has_artboards()) else { return Vec::new() };
    if app.ui.tool != Tool::Move || app.ui.transform.is_some() || drag_zoom(app) != 1.0 {
        return Vec::new();
    }
    let doc = &st.doc;
    let moved = move_targets(doc, st.selected_layers());
    let [only] = moved.as_slice() else { return Vec::new() };
    let Some(home) = doc.artboard_of(*only).filter(|home| home != only) else { return Vec::new() };
    if doc.layer(*only).is_none_or(|l| matches!(l.content, LayerContent::Text(_))) {
        return Vec::new();
    }
    let boards = doc.artboards();
    let Some(from) = boards.iter().find(|(id, ..)| *id == home).map(|(_, _, board)| board.rect) else { return Vec::new() };
    let [x0, y0, x1, y1] = rect;
    let shown = |id: LayerId| doc.layer(id).is_some_and(|l| l.visible);
    let repeat = |to: photocraft_geom::Rect| {
        [
            Point::new(x0 + f64::from(to.x0) - f64::from(from.x0), y0 + f64::from(to.y0) - f64::from(from.y0)),
            Point::new(x1 + f64::from(to.x1) - f64::from(from.x1), y1 + f64::from(to.y1) - f64::from(from.y1)),
        ]
    };
    boards.into_iter().filter(|(id, ..)| *id != home && shown(*id)).flat_map(|(_, _, board)| repeat(board.rect)).collect()
}

/// Whether the layers beside a moved box count for equal spacing: a Move-tool drag of layers with Smart Guides on, as
/// measured. The equal gaps are marked in every snap state (#28342), and the box is pulled to them while it snaps to
/// layers (#19831). A floating selection, an open Free Transform and the other tools keep today's snapping.
fn spaces_equally(app: &PhotocraftApp, options: &SnapOptions, moving_pixels: Option<bool>) -> bool {
    options.smart_guides && moving_pixels == Some(false) && app.ui.transform.is_none()
}

/// View › Snap To (the document's targets, #19610) and View › Show › Smart Guides.
pub(crate) fn options(app: &PhotocraftApp, doc: Option<DocId>) -> SnapOptions {
    let st = &app.ui.view.snap_to_of(doc);
    let show = app.document_show(doc);
    let mut o = SnapOptions::default();
    o.on = app.document_snap(doc);
    o.guides = st.guides && GuideKinds::shown(app, doc).any();
    o.grid = st.grid && app.grid_visible(doc);
    o.layers = st.layers;
    o.document_bounds = st.document_bounds;
    o.selection = !selection_moves(app, moving_pixels(app).unwrap_or(false)) && !draws_marquee(app);
    o.smart_guides = app.ui.view.shows(show.smart_guides);
    o
}

/// Whether the user slices' edges are targets: View › Snap To › Slices while View › Show › Slices
/// is visible, for a Move-tool drag (#19609), the drawing tools of [`draws_to_slices`], a slice
/// the Slice tool draws (#26602) and a Slice Select drag of a slice or its handles (#26588). Slices hidden, or another
/// tool, keep today's behaviour.
fn snaps_to_slices(app: &PhotocraftApp) -> bool {
    // A guide dragged from the ruler and an open Free Transform are not the Slice tool's own drag.
    let draws_slice = app.ui.tool == Tool::Slice && !app.guide_dragging && app.ui.transform.is_none();
    app.ui.view.snap_to_of(app.session.active().map(|st| st.doc.id)).slices
        && app.ui.view.shows(app.active_show().slices)
        && (draws_slice || moves_as_move_tool(app) || draws_to_slices(app) || app.ui.tool == Tool::SliceSelect)
}

/// Whether the active tool's drags snap to slice edges as measured in the reference application: the Rectangular
/// Marquee, the Rectangle and the Crop tool (#27954), the Elliptical Marquee, the Ellipse and the Line tool (#32890).
/// The other drawing tools are not measured. A guide dragged from the ruler and an open Free Transform are not the
/// tool's own drag.
fn draws_to_slices(app: &PhotocraftApp) -> bool {
    let draws = matches!(app.ui.tool, Tool::RectMarquee | Tool::EllipseMarquee | Tool::Rectangle | Tool::EllipseShape | Tool::Line | Tool::Crop);
    draws && !app.guide_dragging && app.ui.transform.is_none()
}

/// The stored slice a Slice Select drag moves or resizes, which is no target for itself (#26588): the slice the drag
/// shows, else the selected one (the press selects the slice before its drag begins). `None` for another tool.
fn dragged_slice(app: &PhotocraftApp) -> Option<u32> {
    if app.ui.tool != Tool::SliceSelect {
        return None;
    }
    let number = app.ui.slices.preview.map(|(number, _)| number).or(app.ui.slices.selected)?;
    let st = app.session.active()?;
    photocraft_doc::slices::resolve(&st.doc).into_iter().find(|r| r.number == number)?.id
}

/// Whether the artboards' boards are the only layer targets: while the Perspective Crop tool draws (not its Command
/// stand-in for the Move tool), a box drag's start snaps to artboard edges as the reference application's does
/// (#18087), and the other layers' edges, never measured for this tool, stay out as before.
fn boards_only(app: &PhotocraftApp) -> bool {
    app.ui.tool == Tool::PerspectiveCrop && !moves_as_move_tool(app)
}

/// The edges of the user slices and the layer-based slices (#27955) as shown, cut to the canvas, and the canvas edges
/// (the automatic slices' outer edges) once such a slice exists. The automatic whole-image slice alone does not pull.
/// `moving` are the layers the drag moves: a slice that follows one of them moves along, so it does not count at all.
/// `skip` is the slice a Slice Select drag moves (#26588): it is no target for itself.
fn add_slice_targets(targets: &mut SnapTargets, doc: &photocraft_doc::Document, bounds: Rect, moving: &[LayerId], skip: Option<u32>) {
    let mut any = false;
    for slice in &doc.slices.list {
        let r = slice.rect.intersect(&doc.bounds());
        if slice.origin == photocraft_doc::slices::SliceOrigin::Auto || r.is_empty() {
            continue;
        }
        // A group's slice follows the layers inside the group.
        if slice.layer.is_some_and(|l| crate::move_ui::with_descendants(doc, &[l]).iter().any(|l| moving.contains(l))) {
            continue;
        }
        any = true;
        // The dragged slice still counts as a slice for the canvas edges.
        if skip == Some(slice.id) {
            continue;
        }
        for (along, position) in [(Axis::Y, r.x0), (Axis::Y, r.x1), (Axis::X, r.y0), (Axis::X, r.y1)] {
            targets.add(SnapTarget::new(along, position as f64, SnapKind::Guide));
        }
    }
    if any {
        for (along, position) in [(Axis::Y, bounds.x0), (Axis::Y, bounds.x1), (Axis::X, bounds.y0), (Axis::X, bounds.y1)] {
            targets.add(SnapTarget::new(along, position, SnapKind::Bounds));
        }
    }
}

/// The grid: major spacing over the subdivisions, per axis, counted from the origin.
fn grid(app: &PhotocraftApp, st: &photocraft_engine::DocState) -> (Point, Vec2) {
    let prefs = app.session.prefs();
    let g = &prefs.guides_grid_and_slices;
    let ppi = prefs.units_and_rulers.point_size.per_inch();
    let size = [st.doc.size.width as f64, st.doc.size.height as f64];
    let [x, y] = crate::rulers::grid_major_px(g, st.doc.resolution_dpi.max(1.0) as f64, size, ppi).map(|step| step / g.subdivisions.max(1) as f64);
    (Point::ORIGIN, Vec2::new(x, y))
}

fn add_point_type_targets(targets: &mut SnapTargets, geometry: PointTypeGuides, previous: [f64; 4]) {
    let [x0, y0, x1, y1] = geometry.glyphs.map(f64::round);
    targets.add_object(Rect::new(x0, y0, x1, y1));
    let [x, y] = geometry.origin;
    let [left, top, right, bottom] = previous;
    let edge = SnapKind::LayerEdge;
    let center = SnapKind::LayerCenter;
    for (along, position, kind, span) in [
        (Axis::X, y, edge, (x, x1.max(x))),
        (Axis::Y, x, edge, (y, y1.max(y))),
        (Axis::Y, x0, edge, (y0, y1)),
        (Axis::Y, x1, edge, (y0, y1)),
        (Axis::X, y0, edge, (x0, x1)),
        (Axis::X, y1, edge, (x0, x1)),
        (Axis::Y, left.midpoint(right), center, (top, bottom)),
        (Axis::X, top.midpoint(bottom), center, (left, right)),
    ] {
        let mut target = SnapTarget::new(along, position, kind);
        target.span = Some(span);
        targets.add(target);
    }
}

/// The Background's lines, which mark coincidences with Snap off. The canvas itself is no neighbour for equal spacing, so
/// it is not added whole as `add_rect` would.
fn add_background_lines(targets: &mut SnapTargets, r: Rect) {
    let center = r.center();
    for (along, stops, span) in [(Axis::Y, [r.x0, r.x1, center.x], (r.y0, r.y1)), (Axis::X, [r.y0, r.y1, center.y], (r.x0, r.x1))] {
        for (position, kind) in stops.into_iter().zip([SnapKind::LayerEdge, SnapKind::LayerEdge, SnapKind::LayerCenter]) {
            let mut target = SnapTarget::new(along, position, kind);
            target.span = Some(span);
            targets.add(target);
        }
    }
}

/// What `build` does besides the document's own targets: the preferences and the kinds that decide which guides are
/// drawn, equal spacing, the start boxes of the dragged groups' layers, the slices' edges, and leaving out layers
/// locked with Lock All or, for floating pixels, every layer but the canvas and the boards.
#[derive(Clone, Copy)]
struct BuildFlags<'a> {
    prefs: &'a GuidesGridAndSlices,
    equal_gaps: bool,
    group_start: bool,
    slices: bool,
    skip_slice: Option<u32>,
    skip_locked: bool,
    floating: bool,
    guide_kinds: GuideKinds,
}

fn build(
    st: &photocraft_engine::DocState,
    options: &SnapOptions,
    exclude: &[LayerId],
    points: &[Point],
    grid: (Point, Vec2),
    BuildFlags { prefs, equal_gaps, group_start, slices, skip_slice, skip_locked, floating, guide_kinds }: BuildFlags<'_>,
) -> SnapTargets {
    let doc = &st.doc;
    let bounds = Rect::new(0.0, 0.0, doc.size.width as f64, doc.size.height as f64);
    // Layer and selection edges snap a box beside them too, as in the reference application: their spans only shape
    // the drawn smart guide.
    let mut t = SnapTargets::new().reach_past_spans().with_document(options, bounds, [], Some(grid));
    if options.on && options.guides {
        // The drawn guides, each over the length it is drawn with (#27081).
        for guide in crate::rulers::drawn_guides(doc, st.active_layer, guide_kinds, prefs) {
            let mut target = SnapTarget::new(guide.along, guide.position, SnapKind::Guide);
            target.pull_extent = guide.extent;
            t.add(target);
        }
    }
    if equal_gaps && options.layers {
        t = t.pull_to_equal_gaps();
    }
    if options.layers || equal_gaps {
        // The Background's lines are the canvas edges and centre, which pull only with Snap To › Document Bounds
        // (#27922). With Snap off nothing pulls and `with_document` adds no canvas lines, so there it still marks the
        // coincidences.
        let canvas = doc.background().map(|l| l.id);
        let background = canvas.filter(|_| options.on);
        for (path, _, l) in doc.walk() {
            // Selected pixels snap to no other layer. The Background and the boards stay: they are the canvas's edges.
            if floating && canvas != Some(l.id) && l.artboard().is_none() {
                continue;
            }
            if !doc.shown_at(&path) || background == Some(l.id) || exclude.contains(&l.id) || (skip_locked && doc.locks_at(&path).all) {
                continue;
            }
            if let Some(r) = target_rect_of(doc, l) {
                let geometry = point_type_guides(doc, l);
                let [x0, y0, x1, y1] = match &geometry {
                    Some(type_guides) => type_guides.glyphs.map(f64::round),
                    None => stroked_path_rect(doc, l).unwrap_or(r),
                };
                let rect = Rect::new(x0, y0, x1, y1);
                if !options.layers {
                    // Snap To › Layers off: no line and no pull, only a neighbour whose equal gaps are marked (#28342).
                    if canvas != Some(l.id) {
                        t.add_object(rect);
                    }
                } else if let Some(geometry) = geometry {
                    add_point_type_targets(&mut t, geometry, r);
                } else if canvas == Some(l.id) {
                    add_background_lines(&mut t, rect);
                } else if options.on && rect == bounds && l.artboard().is_none() {
                    // The edges of a layer that fills the canvas are the canvas edges, which pull only with Document
                    // Bounds (#32908). Its centre lines are not measured and stay targets, and it stays a
                    // neighbour for equal spacing, as `add_rect` makes it.
                    t.add_object(rect);
                    for (along, position, span) in [(Axis::Y, x0.midpoint(x1), (y0, y1)), (Axis::X, y0.midpoint(y1), (x0, x1))] {
                        let mut target = SnapTarget::new(along, position, SnapKind::LayerCenter);
                        target.span = Some(span);
                        t.add(target);
                    }
                } else {
                    t.add_rect(rect, SnapKind::LayerEdge, SnapKind::LayerCenter);
                }
            }
        }
    }
    if options.layers {
        for p in points {
            for (along, position, at) in [(Axis::Y, p.x, p.y), (Axis::X, p.y, p.x)] {
                // A centre: the line of a box that meets the point with its own centre ends there, as at its start (#28345).
                let mut target = SnapTarget::new(along, position, SnapKind::LayerCenter);
                target.span = Some((at, at));
                t.add(target);
            }
        }
    }
    if group_start {
        for start in start_boxes(doc, &move_targets(doc, st.selected_layers())) {
            add_start_box(&mut t, start, None);
        }
    }
    if options.on && slices {
        add_slice_targets(&mut t, doc, bounds, exclude, skip_slice);
    }
    if options.selection
        && let Some(sel) = &doc.selection
    {
        let b = sel.content_bounds();
        if !b.is_empty() {
            t.add_rect(Rect::new(b.x0 as f64, b.y0 as f64, b.x1 as f64, b.y1 as f64), SnapKind::Selection, SnapKind::Selection);
        }
    }
    t
}

#[cfg(test)]
fn targets(app: &PhotocraftApp, idx: usize, exclude: &[LayerId]) -> Arc<SnapTargets> {
    let doc = app.session.documents().get(idx).map(|st| st.doc.id);
    let options = options(app, doc);
    let boards_only = app.session.active_index() == Some(idx) && boards_only(app);
    let pixels = moving_pixels(app);
    let scope = Scope { boards_only, path_drag: false, floating: pixels == Some(true) };
    targets_with_options(app, idx, exclude, options, Vec::new(), spaces_equally(app, &options, pixels), scope)
}

/// Once a Move gesture owns the press, use its actual kind and selection to exclude targets. `start` is the box the drag
/// started from: inside the tool pass the Move tool is out of `app`, so it cannot be read there.
pub(crate) fn move_snap_targets(app: &PhotocraftApp, idx: usize, mut options: SnapOptions, moving_pixels: bool, start: Option<[f64; 4]>) -> Arc<SnapTargets> {
    options.selection = !selection_moves(app, moving_pixels);
    let exclude = moving_set_for(app, Some(moving_pixels));
    let equal_gaps = spaces_equally(app, &options, Some(moving_pixels));
    let start = start.filter(|_| !moving_pixels && app.session.active_index() == Some(idx));
    let points = start.map_or_else(Vec::new, |rect| board_points(app, rect));
    targets_with_options(app, idx, &exclude, options, points, equal_gaps, Scope { floating: moving_pixels, ..Scope::default() })
}

/// What a target set leaves out beyond the moving layers.
#[derive(Clone, Copy, Default)]
struct Scope {
    /// All layers but the boards.
    boards_only: bool,
    /// A Path Selection outline snap: the locked layers, also once the release has ended the drag.
    path_drag: bool,
    /// The Move tool drags selected pixels: they snap to guides and the canvas, not to other layers (#28927).
    floating: bool,
}

/// Build or reuse the snap targets for a document revision, options, grid and excluded layers. The
/// same `Arc` comes back while those stay, plus a live drag's `points` in the other artboards, whether a moved box snaps to equal spacing and what `scope` leaves out.
fn targets_with_options(
    app: &PhotocraftApp,
    idx: usize,
    exclude: &[LayerId],
    options: SnapOptions,
    points: Vec<Point>,
    equal_gaps: bool,
    Scope { boards_only, path_drag, floating }: Scope,
) -> Arc<SnapTargets> {
    let Some(st) = app.session.documents().get(idx) else { return Arc::new(SnapTargets::new()) };
    let grid = grid(app, st);
    let fonts = (options.layers || equal_gaps).then(|| {
        let generation = photocraft_text::fonts::shared_generation();
        (generation, generation != 0 && photocraft_text::try_shared().is_some())
    });
    let slices = app.session.active_index() == Some(idx) && snaps_to_slices(app);
    let skip_slice = if slices { dragged_slice(app) } else { None };
    let group_start = app.session.active_index() == Some(idx) && pulls_to_group_start(app, &options, floating);
    let skip_locked = path_drag || skip_locked(app, idx);
    let prefs = &app.session.prefs().guides_grid_and_slices;
    let guide_kinds = GuideKinds::shown(app, Some(st.doc.id));
    let key = Key {
        doc: st.doc.id,
        revision: st.revision,
        options,
        exclude: exclude.to_vec(),
        grid: Some([grid.1.x.to_bits(), grid.1.y.to_bits()]),
        fonts,
        points,
        equal_gaps,
        group_start,
        slices,
        skip_slice,
        boards_only,
        skip_locked,
        guide_rule: (st.active_layer.and_then(|id| st.doc.artboard_of(id)), prefs.show_inactive_artboard_guides),
        floating,
        guide_kinds,
    };
    let mut cache = app.snap_cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(c) = cache.as_ref().filter(|c| c.key == key) {
        return c.targets.clone();
    }
    // Only the boards stay layer targets: every other layer is left out as a moving one is.
    let boards: Vec<LayerId>;
    let exclude = if boards_only {
        boards = exclude.iter().copied().chain(st.doc.walk().into_iter().filter(|(_, _, l)| l.artboard().is_none()).map(|(_, _, l)| l.id)).collect();
        &boards
    } else {
        exclude
    };
    let targets = Arc::new(build(
        st,
        &options,
        exclude,
        &key.points,
        grid,
        BuildFlags { prefs, equal_gaps, group_start, slices, skip_slice, skip_locked, floating, guide_kinds },
    ));
    *cache = Some(SnapCache { key, targets: targets.clone() });
    targets
}

/// The canvas `Snap` of document `idx`: View › Snap To over its targets, without the layers a drag moves, on the
/// pixel grid where `pixel_grid` says.
pub(crate) fn snap(app: &PhotocraftApp, idx: usize) -> Snap {
    let active = app.session.active_index() == Some(idx);
    let doc = app.session.documents().get(idx).map(|st| st.doc.id);
    Snap::new(canvas_targets(app, idx, None), options(app, doc)).whole_pixels(active && pixel_grid(app))
}

/// The targets [`snap`] gives the canvas for document `idx`, the same cached `Arc`, also without `moving`: a Path
/// Selection drag snaps its outline over them itself, to end its smart guides at the outline and to draw none for a
/// saved path (#19818). It names the shape it moves, since its release pass has already ended the drag
/// `moving_set` reads.
pub(crate) fn canvas_targets(app: &PhotocraftApp, idx: usize, moving: Option<LayerId>) -> Arc<SnapTargets> {
    let active = app.session.active_index() == Some(idx);
    let mut exclude = if active { moving_set(app) } else { Vec::new() };
    if let Some(id) = moving.filter(|id| !exclude.contains(id)) {
        exclude.push(id);
    }
    let doc = app.session.documents().get(idx).map(|st| st.doc.id);
    let options = options(app, doc);
    let pixels = moving_pixels(app);
    let equal_gaps = active && spaces_equally(app, &options, pixels);
    let scope = Scope { boards_only: active && boards_only(app), path_drag: moving.is_some(), floating: active && pixels == Some(true) };
    // The mover gives a box only while it drags whole layers.
    let start = app.canvas_tools.mover.dragged_box().filter(|_| active);
    let points = start.map_or_else(Vec::new, |(rect, _)| board_points(app, rect));
    targets_with_options(app, idx, &exclude, options, points, equal_gaps, scope)
}

/// Whether the active document's points round to whole pixels: Preferences › Tools › Snap Vector Tools and
/// Transforms to Pixel Grid, for the Pen's, the Curvature Pen's and the Line tool's points (production `pixel_round`)
/// and for an open Free Transform of shape layers or a path, moved or scaled (#5751). The transform box rounds only an
/// upright box at least a unit wide. The box tools' points stay as the pointer put them: their box grows outward
/// ([`box_pixels`]).
fn pixel_grid(app: &PhotocraftApp) -> bool {
    if !app.session.prefs().tools.snap_vector_tools_and_transforms_to_pixel_grid {
        return false;
    }
    let Some(t) = app.ui.transform.as_ref() else {
        return matches!(app.ui.tool, Tool::Pen | Tool::CurvaturePen | Tool::Line);
    };
    if t.selection || t.session.warp().is_some() || t.content_aware.is_some() || t.target.is_some() {
        return false;
    }
    let shapes = |st: &photocraft_engine::DocState| {
        crate::transform_tool::moving_layers(t).iter().all(|id| st.doc.layer(*id).is_some_and(|l| matches!(l.content, photocraft_doc::LayerContent::Shape(_))))
    };
    t.path.is_some() || app.session.active().is_some_and(shapes)
}

/// How a Shape tool's box drag lands on the pixel grid. With Snap Vector Tools and Transforms to Pixel Grid on, a
/// Rectangle, Ellipse, Triangle, Polygon or Star box grows to the whole pixels around it, the left and top edges
/// rounded down and the right and bottom edges up, as in the reference application (#19006); rounding each corner to
/// the nearest pixel could shrink it. Otherwise the box keeps the drag's fractions, which Align Edges rounds after
/// (`shapes::snaps_to_pixels`).
pub(crate) fn box_pixels(app: &PhotocraftApp) -> BoxPixels {
    let snaps = app.session.prefs().tools.snap_vector_tools_and_transforms_to_pixel_grid;
    if snaps && matches!(app.ui.tool, Tool::Rectangle | Tool::EllipseShape | Tool::Triangle | Tool::Polygon | Tool::Star) {
        BoxPixels::Outward
    } else {
        BoxPixels::Exact
    }
}

/// The bounds of layer `id` as the Move tool moves and snaps it. `snap::layer_rect` skips groups,
/// which hold no pixels of their own: a group is the layers in it, whole even with a selection (it
/// moves them whole, so clipping its pixel layers to the selection would frame less than moves). An
/// artboard is its board, as the snap targets take it, since the whole board moves.
pub(crate) fn tree_rect(doc: &photocraft_doc::Document, id: LayerId) -> Option<[f64; 4]> {
    let l = doc.layer(id)?;
    let b = if let Some(a) = l.artboard() {
        a.rect
    } else if l.is_group() {
        photocraft_engine::transform_cmds::transform_bounds(doc, l)
    } else {
        return layer_rect(doc, id);
    };
    (!b.is_empty()).then(|| [b.x0, b.y0, b.x1, b.y1].map(f64::from))
}

/// [`tree_rect`] as a Move-tool drag of layer `id` snaps it: a stroked shape by its path (#28922).
/// A group that holds one is not measured and keeps its whole box.
pub(crate) fn snapping_rect(doc: &photocraft_doc::Document, id: LayerId) -> Option<[f64; 4]> {
    let shown = tree_rect(doc, id)?;
    Some(doc.layer(id).and_then(|l| stroked_path_rect(doc, l)).unwrap_or(shown))
}

/// The boards a Move-tool drag outlines in the Smart Guides colour (#25459), in document units: each artboard in the
/// drag at its place `by` from where it started, and each other board, when an edge or the centre of the two lines up
/// on either axis. Empty with Smart Guides off (View › Show › Smart Guides, or View › Extras) or when nothing lines up.
pub(crate) fn lined_up_boards(app: &PhotocraftApp, by: [f64; 2]) -> Vec<[f64; 4]> {
    let Some(st) = app.session.active().filter(|st| options(app, Some(st.doc.id)).smart_guides) else { return Vec::new() };
    let moving = moving_set(app);
    let (mut dragged, mut still) = (Vec::new(), Vec::new());
    for (id, _, board) in st.doc.artboards() {
        let r = [board.rect.x0, board.rect.y0, board.rect.x1, board.rect.y1].map(f64::from);
        if moving.contains(&id) {
            dragged.push([r[0] + by[0], r[1] + by[1], r[2] + by[0], r[3] + by[1]]);
        } else if st.doc.layer(id).is_some_and(|l| l.visible) {
            // A hidden board is no snap target, so lining up with it is not outlined.
            still.push(r);
        }
    }
    // The left, centre and right (or top, centre and bottom) of `r` along the axis that starts at index `i`.
    let stops = |r: &[f64; 4], i: usize| [r[i], (r[i] + r[i + 2]) / 2.0, r[i + 2]];
    let lined_up = |a: &[f64; 4], b: &[f64; 4]| [0, 1].iter().any(|&i| stops(a, i).iter().any(|p| stops(b, i).iter().any(|q| (p - q).abs() < 0.5)));
    let mut out: Vec<[f64; 4]> = Vec::new();
    for a in &dragged {
        for b in still.iter().filter(|b| lined_up(a, b)) {
            for r in [a, b] {
                if !out.contains(r) {
                    out.push(*r);
                }
            }
        }
    }
    out
}

/// The Smart Guides colour from Preferences › Guides, Grid & Slices; `None` when it does not parse
/// (the guides' own colour).
pub(crate) fn smart_guide_color(app: &PhotocraftApp) -> Option<DataColor> {
    photocraft_engine::prefs::parse_hex(&app.session.prefs().guides_grid_and_slices.smart_guide_color)
        .map(|c| DataColor::new(Color32::from_rgb(c[0], c[1], c[2])))
}

#[cfg(test)]
#[path = "snap_artboard_guides_tests.rs"]
mod snap_artboard_guides_tests;
#[cfg(test)]
#[path = "snap_background_target_tests.rs"]
mod snap_background_target_tests;
#[cfg(test)]
#[path = "snap_centre_line_tests.rs"]
mod snap_centre_line_tests;
#[cfg(test)]
#[path = "snap_equal_spacing_snap_tests.rs"]
mod snap_equal_spacing_snap_tests;
#[cfg(test)]
#[path = "snap_hidden_group_target_tests.rs"]
mod snap_hidden_group_target_tests;
#[cfg(test)]
#[path = "snap_perspective_crop_artboard_tests.rs"]
mod snap_perspective_crop_artboard_tests;
#[cfg(test)]
#[path = "snap_selected_pixels_tests.rs"]
mod snap_selected_pixels_tests;
#[cfg(test)]
#[path = "snap_slices_drawing_tests.rs"]
mod snap_slices_drawing_tests;
#[cfg(test)]
#[path = "snap_slices_target_tests.rs"]
mod snap_slices_target_tests;
#[cfg(test)]
#[path = "snap_start_position_artboard_tests.rs"]
mod snap_start_position_artboard_tests;
#[cfg(test)]
#[path = "snap_start_position_centre_line_length_tests.rs"]
mod snap_start_position_centre_line_length_tests;
#[cfg(test)]
#[path = "snap_start_position_group_tests.rs"]
mod snap_start_position_group_tests;
#[cfg(test)]
#[path = "snap_start_position_no_pull_tests.rs"]
mod snap_start_position_no_pull_tests;
#[cfg(test)]
#[path = "snap_start_position_opposite_edge_tests.rs"]
mod snap_start_position_opposite_edge_tests;
#[cfg(test)]
#[path = "snap_start_position_other_artboards_tests.rs"]
mod snap_start_position_other_artboards_tests;
#[cfg(test)]
#[path = "snap_start_position_priority_tests.rs"]
mod snap_start_position_priority_tests;
#[cfg(test)]
#[path = "snap_start_position_snap_off_tests.rs"]
mod snap_start_position_snap_off_tests;
#[cfg(test)]
#[path = "snap_start_position_tests.rs"]
mod snap_start_position_tests;
#[cfg(test)]
#[path = "snap_stroked_shape_tests.rs"]
mod snap_stroked_shape_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "snap_type_baseline_tests.rs"]
mod snap_type_baseline_tests;

#[cfg(test)]
#[path = "../single_line_marquee_snap_tests.rs"]
mod single_line_marquee_snap_tests;

#[cfg(test)]
#[path = "snap_layer_slice_target_tests.rs"]
mod snap_layer_slice_target_tests;
