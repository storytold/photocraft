//! The shape layers' canvas controls: the bounding box with eight handles that scales the selected
//! shapes, and the corner radius widgets of live rectangles, polygons and stars.
//!
//! With Path Selection or a shape tool active and shape layers selected, the union of their path
//! bounds shows as a `TransformBox` (no rotate zone, no reference point, no inside move); right after a
//! shape tool added a component to a layer, that component's bounds alone (`AddedComponent`). A drag
//! scales every selected shape with one `edit.transform`, which keeps live shapes live, or the added
//! component with one `path.transform` of its anchors, as one History step named "Transform Path"; no
//! Free Transform session opens. With the Line tool a live line that is
//! the whole selection shows its two ends and two sides instead: a drag of an end only makes the line longer or shorter, one of a side thicker or thinner. The `CornerWidgets` come
//! after the box in the canvas body, so a widget wins a press where both reach.
//!
//! With the Ellipse tool in Path mode the box goes round the Work Path's last component instead, when that is an upright
//! ellipse.
//!
//! Neither control keeps a drag in PhotoCraft: the box's id salt carries the document, its revision,
//! the tool and the selected layers (the Work Path's box: no layers), so a switch, an Undo or a tool change makes a new control and the library cancels
//! the press of the one that is gone.

use std::ops::Range;

use craft::behavior::geometry::quad::{BoxAllow, BoxRules, BoxState, ScaleRule, TransformMode};
use craft::behavior::geometry::{SNAP_PX, SnapLine};
use craft::behavior::kurbo::{BezPath, Point, Rect as DocRect, Vec2};
use craft::behavior::{Axis, EditEvent, GesturePhase};
use craft::draw::ui::corner::{CornerKind, CornerPoint, CornerTarget, CornerWidgets};
use craft::draw::ui::transform::{LineEnd, LineEnds, LineLook, LineSide, RotateZone, TransformBox};
use craft::ui::canvas::ToolHost;
use craft::ui::canvas_controls::SelectionOutline;
use craft::ui::contract::{Bind, Props, Show};
use photocraft_doc::vector::{LiveShape, Path, PathOp};
use photocraft_doc::{DocId, LayerContent, LayerId};
use photocraft_geom::Affine;
use photocraft_vector::shapes;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::CanvasHost;
use crate::direct_select::{PathRef, path_of};
use crate::state::Tool;

#[cfg(test)]
mod box_tests;
#[cfg(test)]
mod corner_tests;
#[cfg(test)]
mod polygon_one_widget_tests;

/// The scale a drag can reach, as `path.transform`'s.
const MIN_SCALE: f64 = 0.01;
const MAX_SCALE: f64 = 100.0;

/// The controls' names in the accessibility tree and in the History step of a drag.
const BOX_LABEL: &str = "Shape bounds";
const CORNERS_LABEL: &str = "Corner radius";
const BOX_OUTLINE_LABEL: &str = "Scaled shape outlines";
const CORNERS_OUTLINE_LABEL: &str = "Rounded shape outlines";

/// Shows the box and the corner widgets over the canvas of `ui`, and the outlines the running drag
/// proposes. The box comes first so a widget wins a press where both reach.
pub(crate) fn show(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let rect = ui.max_rect();
    forget_left_component(app);
    show_box(app, ui, rect);
    show_widgets(app, ui, rect);
}

/// Whether the box or the corner widgets hold a press now. The framework's read covers every canvas
/// control of the active document's canvas; only these two and the Direct Selection controls exist
/// on a shape.
pub(crate) fn editing(app: &PhotocraftApp) -> bool {
    let Some(idx) = app.session.active_index() else { return false };
    ToolHost::controls_pressing(app.ctx(), CanvasHost::primary(app, idx).canvas_id())
}

/// The salt that ends a control's press when the document, an edit under it or the tool changes.
fn salt(app: &PhotocraftApp) -> Option<(DocId, u64, Tool)> {
    app.session.active().map(|st| (st.doc.id, st.revision, app.ui.tool))
}

// ---------------------------------------------------------------------------------------------
// The scale box

/// The tools that show the box, while View › Extras and View › Show › Target Path show paths
/// (hidden handles take no press), unless a click deselected the shape's path (#27735).
pub(crate) fn box_shows(app: &PhotocraftApp) -> bool {
    app.ui.transform.is_none()
        && !crate::blur_pins::gallery_open(app)
        && !crate::vector_ui::shape_tool_paints_channel(app)
        && app.ui.view.shows(app.active_show().target_path)
        && !crate::vector_ui::shape_path_unselected(app)
        && matches!(
            app.ui.tool,
            Tool::PathSelection | Tool::Rectangle | Tool::EllipseShape | Tool::Triangle | Tool::Polygon | Tool::Star | Tool::Line | Tool::CustomShape
        )
}

/// Does a shape tool draw a new shape over the handles of layer `id`? On a hidden or fully locked layer it does, its
/// groups' eyes and locks included. Path Selection and Move weren't measured and keep the handles.
fn draws_over(app: &PhotocraftApp, id: LayerId) -> bool {
    if matches!(app.ui.tool, Tool::PathSelection | Tool::Move) {
        return false;
    }
    let Some(doc) = app.session.active().map(|st| &st.doc) else { return false };
    doc.path_of(id).is_some_and(|path| !doc.shown_at(&path) || doc.locks_at(&path).all)
}

/// The shape layers the box or a corner widget is editing: the selected shape layers while one of them holds a press,
/// without those a shape tool [`draws_over`]; one of those hides the box, which leaves only the shapes with widgets.
/// They are not snap targets, so a handle does not snap to the starting edges and centres of the shapes it scales.
pub(crate) fn pressed_layers(app: &PhotocraftApp) -> Vec<LayerId> {
    // The Work Path's box edits no layer.
    if !editing(app) || work_ellipse(app).is_some() {
        return Vec::new();
    }
    let mut layers: Vec<LayerId> = if box_shows(app) {
        selection(app, live_line(app).is_some()).map(|(layers, _)| layers.into_iter().map(LayerId).collect()).unwrap_or_default()
    } else {
        Vec::new()
    };
    // The corner widgets show without the box (Target Path hidden, the Move tool) and beside other layers in a mixed
    // selection: the shapes they round are not targets either.
    for target in corner_targets(app) {
        let id = LayerId(target.key);
        if !layers.contains(&id) {
            layers.push(id);
        }
    }
    layers
}

/// The component a shape tool's drag added last to a shape layer that had others: the box goes round it alone (#34018).
#[derive(Clone, Debug, PartialEq)]
pub struct AddedComponent {
    doc: DocId,
    layer: LayerId,
    /// Its subpaths, the last ones of the layer's path.
    subpaths: Range<usize>,
}

impl AddedComponent {
    /// The subpaths after the first `before` of shape layer `layer`; `None` with nothing before or after them.
    pub(crate) fn last_in(app: &PhotocraftApp, layer: u64, before: usize) -> Option<Self> {
        let doc = app.session.active()?.doc.id;
        let subpaths = before..path_of(app, &PathRef::Layer(layer))?.subpaths.len();
        (before > 0 && !subpaths.is_empty()).then_some(Self { doc, layer: LayerId(layer), subpaths })
    }
}

/// Selecting another layer ends the added component's box: back on its layer the box goes round the whole path. So
/// does an undo or edit that takes its subpaths away, or a later component could pass for it.
fn forget_left_component(app: &mut PhotocraftApp) {
    let count = |c: &AddedComponent| path_of(app, &PathRef::Layer(c.layer.0)).map(|path| path.subpaths.len());
    let left = |c: &AddedComponent| {
        let here = app.session.active().filter(|st| st.doc.id == c.doc);
        here.is_some_and(|st| st.selected_layers() != [c.layer] || count(c) != Some(c.subpaths.end))
    };
    if app.ui.added_component.as_ref().is_some_and(left) {
        app.ui.added_component = None;
    }
}

/// The subpaths of `path`, the path of layer `id`, that the shape tools' box goes round instead of the whole path. An
/// undo of the drag that added them, or an edit that adds or removes subpaths, gives the whole path its box back. A
/// component with no width or height (a level line without weight) has no box to scale, so the whole path keeps its own.
/// So does a layer with its position or its pixels locked: `edit.transform` refuses the first and scales the second,
/// `path.transform` does the opposite. The Custom Shape tool's box is the one of the layer it placed.
fn boxed_component(app: &PhotocraftApp, id: LayerId, path: &Path) -> Option<Range<usize>> {
    let st = app.session.active()?;
    let added = app.ui.added_component.as_ref()?;
    let locks = st.doc.effective_locks(id);
    let holds = crate::vector_ui::is_shape_tool(app.ui.tool)
        && app.ui.tool != Tool::CustomShape
        && (st.doc.id, st.selected_layers()) == (added.doc, &[id][..])
        && added.layer == id
        && !(locks.position || locks.pixels)
        && added.subpaths.end == path.subpaths.len();
    if !holds {
        return None;
    }
    let (x0, y0, x1, y1) = component_bounds(path, added.subpaths.clone())?;
    (x1 > x0 && y1 > y0).then(|| added.subpaths.clone())
}

/// The bounds of some `subpaths` of `path`, their handles included.
fn component_bounds(path: &Path, subpaths: Range<usize>) -> Option<(f64, f64, f64, f64)> {
    Path { subpaths: path.subpaths.get(subpaths)?.to_vec(), ..Default::default() }.control_bounds()
}

/// The anchors of the added component the box goes round, `None` when it goes round whole layers.
fn boxed_anchors(app: &PhotocraftApp, layers: &[u64]) -> Option<Vec<[usize; 2]>> {
    let &[id] = layers else { return None };
    let path = path_of(app, &PathRef::Layer(id))?;
    let subpaths = boxed_component(app, LayerId(id), &path)?;
    Some(subpaths.flat_map(|s| (0..path.subpaths.get(s).map_or(0, |sub| sub.knots.len())).map(move |k| [s, k])).collect())
}

/// The selected shape layers and the box round their paths `[x0, y0, x1, y1]`. `None` unless at least
/// one layer is selected and all are shape layers whose handles the tool takes (not [`draws_over`]). A box
/// with no extent along one axis counts only when `flat_ok` (a level or upright live line).
fn selection(app: &PhotocraftApp, flat_ok: bool) -> Option<(Vec<u64>, [f64; 4])> {
    let st = app.session.active()?;
    let ids = st.selected_layers();
    if ids.is_empty() {
        return None;
    }
    // #13472: with the Custom Shape tool, the box goes on the layer that tool last placed, and on no other
    // selection. A placed custom shape is a plain path shape in the document, like a Pen or Make Shape one,
    // so those layers keep today's no-box look with this tool (not measured); the placement record lives in
    // the Shapes panel's state, set by the tool's own drag.
    if app.ui.tool == Tool::CustomShape {
        let (doc, placed) = app.ui.presets_ui.placed_custom_shape?;
        if st.doc.id != doc || ids != [LayerId(placed)] {
            return None;
        }
    }
    let mut layers = Vec::with_capacity(ids.len());
    let mut rect: Option<[f64; 4]> = None;
    for &id in ids {
        if draws_over(app, id) {
            return None;
        }
        let l = st.doc.layer(id)?;
        let LayerContent::Shape(sh) = &l.content else { return None };
        let (x0, y0, x1, y1) = match boxed_component(app, id, &sh.path) {
            Some(subpaths) => component_bounds(&sh.path, subpaths)?,
            None => sh.path.control_bounds()?,
        };
        rect = Some(rect.map_or([x0, y0, x1, y1], |r| [r[0].min(x0), r[1].min(y0), r[2].max(x1), r[3].max(y1)]));
        layers.push(l.id.0);
    }
    let r = rect.filter(|r| {
        r.iter().all(|v| v.is_finite()) && if flat_ok { r[2] >= r[0] && r[3] >= r[1] && (r[2] > r[0] || r[3] > r[1]) } else { r[2] > r[0] && r[3] > r[1] }
    })?;
    Some((layers, r))
}

/// With the Line tool, the active layer's live line when it is the whole selection, and its look: its ends, its
/// sides and, with an arrowhead, the corners of the box aligned with the segment.
fn live_line(app: &PhotocraftApp) -> Option<(LineLook, LiveShape)> {
    if app.ui.tool != Tool::Line {
        return None;
    }
    let st = app.session.active()?;
    let id = st.active_layer?;
    if st.selected_layers() != [id] {
        return None;
    }
    let LayerContent::Shape(sh) = &st.doc.layer(id)?.content else { return None };
    let live = sh.live.as_ref()?;
    let (from, to, arrow) = match live {
        LiveShape::Line { from, to, .. } => (*from, *to, false),
        LiveShape::ArrowLine { from, to, start, end, .. } => (*from, *to, *start || *end),
        _ => return None,
    };
    let len = (to[0] - from[0]).hypot(to[1] - from[1]);
    if !(from.iter().chain(&to).all(|v| v.is_finite()) && len > 0.0) {
        return None;
    }
    let rotated = arrow.then(|| {
        // The path's control points in the segment's frame: `u` along it, `n` across it.
        let (u, n) = ([(to[0] - from[0]) / len, (to[1] - from[1]) / len], [(from[1] - to[1]) / len, (to[0] - from[0]) / len]);
        let at = |a: f64, b: f64| Point::new(from[0] + u[0] * a + n[0] * b, from[1] + u[1] * a + n[1] * b);
        let mut r = [0.0, 0.0, len, 0.0];
        for p in sh.path.subpaths.iter().flat_map(|s| &s.knots).flat_map(|k| [k.anchor, k.in_ctrl, k.out_ctrl]) {
            let (dx, dy) = (p.x - from[0], p.y - from[1]);
            let (a, b) = (dx * u[0] + dy * u[1], dx * n[0] + dy * n[1]);
            r = [r[0].min(a), r[1].min(b), r[2].max(a), r[3].max(b)];
        }
        [at(r[0], r[1]), at(r[2], r[1]), at(r[2], r[3]), at(r[0], r[3])]
    });
    // Free ends: a box handle would scale the upright box, and with it the line's thickness (#33235).
    let look = LineLook::new(Point::new(from[0], from[1]), Point::new(to[0], to[1])).with_outline(rotated).ends(LineEnds::Free);
    let sides = photocraft_engine::vector_cmds::line_sides(live).map(|sides| sides.map(|p| Point::new(p[0], p[1])));
    let look = look.with_sides(sides);
    Some((look, live.clone()))
}

/// The bounds of `state`'s four corners.
fn bounds_of(state: &BoxState) -> [f64; 4] {
    let xs = state.quad.map(|p| p.x);
    let ys = state.quad.map(|p| p.y);
    [
        xs.into_iter().fold(f64::INFINITY, f64::min),
        ys.into_iter().fold(f64::INFINITY, f64::min),
        xs.into_iter().fold(f64::NEG_INFINITY, f64::max),
        ys.into_iter().fold(f64::NEG_INFINITY, f64::max),
    ]
}

/// The scale per axis that takes the box `start` to `now`, and the point it scales about. The scale is
/// kept inside what `path.transform` reaches. The point is the one the map leaves in place: the
/// opposite handle for a plain drag, the reference point for ⌥. On an axis that did not scale it is
/// the start box's centre. `None` when nothing scaled or a bound is not finite.
fn box_scale(start: [f64; 4], now: [f64; 4]) -> Option<([f64; 2], [f64; 2])> {
    let axis = |a0: f64, a1: f64, b0: f64, b1: f64| {
        // A box with no extent on this axis (a level or upright line) has nothing to scale there.
        let s = if a1 > a0 { (b1 - b0) / (a1 - a0) } else { 1.0 };
        if !s.is_finite() {
            return None;
        }
        let about = if (s - 1.0).abs() < 1e-9 { (a0 + a1) / 2.0 } else { (b0 - s * a0) / (1.0 - s) };
        Some((s, about))
    };
    let (sx, fx) = axis(start[0], start[2], now[0], now[2])?;
    let (sy, fy) = axis(start[1], start[3], now[1], now[3])?;
    if (sx - 1.0).abs() < 1e-9 && (sy - 1.0).abs() < 1e-9 {
        return None;
    }
    Some(([sx.clamp(MIN_SCALE, MAX_SCALE), sy.clamp(MIN_SCALE, MAX_SCALE)], [fx, fy]))
}

/// The box over the selected shapes, the scale a drag commits, and the outlines it proposes.
fn show_box(app: &mut PhotocraftApp, ui: &mut egui::Ui, rect: egui::Rect) {
    if !box_shows(app) {
        return;
    }
    if let Some(ellipse) = work_ellipse(app) {
        show_work_box(app, ui, rect, ellipse);
        return;
    }
    let line = live_line(app);
    let (Some((layers, bounds)), Some(salt)) = (selection(app, line.is_some()), salt(app)) else { return };
    let anchors = boxed_anchors(app, &layers);
    let start = DocRect::new(bounds[0], bounds[1], bounds[2], bounds[3]);
    let given = BoxState::from_rect(start);
    // The corner of one shape layer follows the pointer and ⇧ keeps the proportions (`ScaleRule::Free`, #33299). The
    // corner of a box round several layers keeps them, by the drag's projection on the diagonal (`ScaleRule::Shape`,
    // #11107), and so does the end of a live line (not measured). An edge scales one way in both.
    let scale = if layers.len() == 1 && line.is_none() { ScaleRule::Free } else { ScaleRule::Shape };
    // Free mode with rotating, skewing and distorting refused. The outside is the tool's, so the rotate zone is
    // the band that a refused rotation leaves undeclared.
    let rules = BoxRules::in_mode(TransformMode::Free).with_allow(BoxAllow::new(false, false, false)).with_scale(scale);
    // The Ellipse and the Polygon tool mark the box's centre; a live line shows its ends and sides instead of the frame.
    let mut transform_box = TransformBox::new(BOX_LABEL, Bind::given(given), start, 0.0)
        .rules(rules)
        .rotate_zone(RotateZone::Band)
        .reference_point(false)
        .inside_moves(false)
        // The arrows stay the tool's: Path Selection nudges the selected components with them (#10920).
        .session_arrows(false)
        .centre_mark(centre_mark(app.ui.tool))
        // The layers too: a layer switch must not hand a line end's press to the next line.
        .id_salt((BOX_LABEL, salt, layers.clone()));
    if let Some((look, _)) = &line {
        transform_box = transform_box.line(*look);
    }
    let out = transform_box.show_at(ui, rect);
    if let Some((look, live)) = &line {
        let along = look.to - look.from;
        if let Some(drag) = &out.line_end {
            let at = on_track(app, look.from, along, drag.at, &out.snapped);
            let dragged = photocraft_engine::vector_cmds::line_end_dragged(live, drag.end == LineEnd::To, [at.x, at.y], drag.mods.alt);
            drag_line(app, ui, rect, layers[0], drag.phase, "scaleLength", dragged);
        }
        if let Some(drag) = &out.line_side {
            // A side moves square to the line, through its middle.
            let at = on_track(app, look.from.midpoint(look.to), Vec2::new(-along.y, along.x), drag.at, &out.snapped);
            let dragged = photocraft_engine::vector_cmds::line_side_dragged(live, drag.side == LineSide::Right, [at.x, at.y], drag.mods.alt);
            drag_line(app, ui, rect, layers[0], drag.phase, "scaleThickness", dragged);
        }
        return;
    }
    // Only this pass's events count: a second pass of the frame sees its own. The box has no session to apply
    // (`apply` and `discard` are ignored), and a key nudge moves nothing here because the box is re-given from
    // the document.
    if let Some(EditEvent::Commit { after, .. } | EditEvent::Set { after, .. }) = out.edit.events.ended() {
        commit_box(app, &layers, anchors, bounds, after);
        return;
    }
    let proposed = out.edit.shown.as_ref().and_then(|shown| shown.same()).map(|shown| **shown).filter(|shown| *shown != given);
    if let Some((scale, about)) = proposed.and_then(|p| box_scale(bounds, bounds_of(&p))) {
        let map = Affine { m: [scale[0], 0.0, 0.0, scale[1], about[0] * (1.0 - scale[0]), about[1] * (1.0 - scale[1])] };
        let paths = layers_paths(app, &layers, |path| {
            let mut scaled = path.transform(&map);
            if let Some(&[first, _]) = anchors.as_ref().and_then(|a| a.first()) {
                // The components before the added one stay.
                scaled.subpaths.iter_mut().zip(&path.subpaths).take(first).for_each(|(now, was)| now.clone_from(was));
            }
            scaled
        });
        SelectionOutline::solid(BOX_OUTLINE_LABEL, &paths).show_at(ui, rect);
    }
}

/// With the Ellipse tool in Path mode, the last component of the active Work Path when it is an upright ellipse:
/// its subpath and box. The document keeps no live shape for a path, so the outline itself says what it is, also
/// after an Undo (#34025). The other shape tools' boxes in Path mode are not measured.
fn work_ellipse(app: &PhotocraftApp) -> Option<(usize, [f64; 4])> {
    if app.ui.tool != Tool::EllipseShape
        || app.ui.tool_options.shape_mode != craft::draw::ui::VectorMode::Path
        || crate::vector_ui::active_path_name(app).as_deref() != Some("work")
    {
        return None;
    }
    let path = app.session.active()?.doc.work_path.as_ref()?;
    let index = path.subpaths.len().checked_sub(1)?;
    // A joined subpath is a hole or part of the component before it.
    if index > 0 && path.effective_op(index) == PathOp::Join {
        return None;
    }
    let sub = path.subpaths.get(index)?;
    let (x0, y0, x1, y1) = Path::new(vec![sub.clone()]).control_bounds()?;
    let [x, y, w, h] = normal_rect([x0, y0, x1 - x0, y1 - y0])?;
    let ellipse = shapes::ellipse(x, y, w, h);
    let knots = &ellipse.subpaths.first()?.knots;
    // A file rounds the points of a path, and a resize scales that error with the ellipse, each axis with its own size.
    let (reach_x, reach_y) = ((w * 1e-4).max(0.01), (h * 1e-4).max(0.01));
    let near = |a: photocraft_geom::Point, b: photocraft_geom::Point| (a.x - b.x).abs() < reach_x && (a.y - b.y).abs() < reach_y;
    let same = sub.closed
        && sub.knots.len() == knots.len()
        && sub.knots.iter().zip(knots).all(|(a, b)| near(a.anchor, b.anchor) && near(a.in_ctrl, b.in_ctrl) && near(a.out_ctrl, b.out_ctrl));
    same.then_some((index, [x0, y0, x1, y1]))
}

/// The box round the Work Path's subpath `index` ([`work_ellipse`]) with its bounds, the scale a drag commits and the
/// outline it proposes. A corner follows the pointer; no centre mark.
fn show_work_box(app: &mut PhotocraftApp, ui: &mut egui::Ui, rect: egui::Rect, (index, bounds): (usize, [f64; 4])) {
    let Some(salt) = salt(app) else { return };
    let start = DocRect::new(bounds[0], bounds[1], bounds[2], bounds[3]);
    let given = BoxState::from_rect(start);
    let rules = BoxRules::in_mode(TransformMode::Free).with_allow(BoxAllow::new(false, false, false)).with_scale(ScaleRule::Free);
    let out = TransformBox::new(BOX_LABEL, Bind::given(given), start, 0.0)
        .rules(rules)
        .rotate_zone(RotateZone::Band)
        .reference_point(false)
        .inside_moves(false)
        .session_arrows(false)
        .id_salt((BOX_LABEL, "work", salt))
        .show_at(ui, rect);
    let ended = match out.edit.events.ended() {
        Some(EditEvent::Commit { after, .. } | EditEvent::Set { after, .. }) => Some(bounds_of(after)),
        _ => None,
    };
    let now = ended.or_else(|| out.edit.shown.as_ref().and_then(|shown| shown.same()).map(|shown| bounds_of(shown)));
    let Some((scale, about)) = now.and_then(|now| box_scale(bounds, now)) else { return };
    let map = Affine { m: [scale[0], 0.0, 0.0, scale[1], about[0] * (1.0 - scale[0]), about[1] * (1.0 - scale[1])] };
    let Some(sub) = app.session.active().and_then(|st| st.doc.work_path.as_ref()?.subpaths.get(index)) else { return };
    if ended.is_some() {
        // The scale of this component's anchors, not the new path: a recorded drag does not replace the whole path.
        let anchors: Vec<[usize; 2]> = (0..sub.knots.len()).map(|knot| [index, knot]).collect();
        // The command scales about the anchors' centre.
        let shift = |a: usize| (about[a] - (bounds[a] + bounds[a + 2]) / 2.0) * (1.0 - scale[a]);
        let params = json!({
            "name": "work",
            "anchors": anchors,
            "scaleX": scale[0],
            "scaleY": scale[1],
            "translateX": shift(0),
            "translateY": shift(1),
            "stepName": photocraft_engine::transform_cmds::TRANSFORM_PATH,
        });
        run_or_report(app, "path.transform", params);
    } else {
        let outline = Path::new(vec![sub.clone()]).transform(&map);
        SelectionOutline::solid(BOX_OUTLINE_LABEL, &[bez_path(&outline)]).show_at(ui, rect);
    }
}

/// One pass of a drag of a live line's end or side that makes it `dragged`, the line and the `scale` parameter of
/// `shape.edit` for it: the outline it proposes, or on the release one "Transform Path" step.
fn drag_line(
    app: &mut PhotocraftApp,
    ui: &mut egui::Ui,
    rect: egui::Rect,
    layer: u64,
    phase: GesturePhase,
    scale: &str,
    dragged: Option<(LiveShape, serde_json::Value)>,
) {
    let Some((line, resize)) = dragged else { return };
    match phase {
        GesturePhase::Cancel => {}
        GesturePhase::Commit => {
            // The change of size, not the new line: a recorded drag resizes the line it plays on.
            let mut params = json!({"layer": layer, "stepName": photocraft_engine::transform_cmds::TRANSFORM_PATH});
            params[scale] = resize;
            run_or_report(app, "shape.edit", params);
        }
        _ => {
            SelectionOutline::solid(BOX_OUTLINE_LABEL, &[bez_path(&shapes::live_path(&line))]).show_at(ui, rect);
        }
    }
}

/// `at` moved square onto the track a handle runs along, through `origin` in the direction `along`, or where that track
/// crosses one of the lines `at` snapped to when the crossing is within the snap reach of that place.
fn on_track(app: &PhotocraftApp, origin: Point, along: Vec2, at: Point, snapped: &[SnapLine]) -> Point {
    let on_line = origin + along * ((at - origin).dot(along) / along.hypot2());
    let Some(view) = crate::canvas::active_view(app) else { return on_line };
    let away = |p: Point| f64::from(view.to_screen(on_line).distance(view.to_screen(p)));
    snapped
        .iter()
        .map(|line| {
            let (step, here) = if line.along == Axis::Y { (along.x, on_line.x) } else { (along.y, on_line.y) };
            on_line + along * ((line.position - here) / step)
        })
        .filter(|crossing| crossing.is_finite() && away(*crossing) <= SNAP_PX)
        .min_by(|a, b| away(*a).total_cmp(&away(*b)))
        .unwrap_or(on_line)
}

/// Does the box mark its centre with `tool`? The Ellipse and the Polygon tool's do (#13314).
fn centre_mark(tool: Tool) -> bool {
    matches!(tool, Tool::EllipseShape | Tool::Polygon)
}

/// `edit.transform` for the box dragged from `bounds` to `after`: one step for every selected layer. A drag
/// that scaled nothing runs nothing. With `anchors` (the added component's) `path.transform` scales those alone.
fn commit_box(app: &mut PhotocraftApp, layers: &[u64], anchors: Option<Vec<[usize; 2]>>, bounds: [f64; 4], after: &BoxState) {
    let Some((scale, reference)) = box_scale(bounds, bounds_of(after)) else { return };
    if let (Some(anchors), Some(layer)) = (anchors, layers.first()) {
        // Scaled about the box's centre and moved, not a `matrix`: its offsets grow with the distance from the
        // document's corner and can pass the command's limit.
        let moved = |axis: usize| (reference[axis] - (bounds[axis] + bounds[axis + 2]) / 2.0) * (1.0 - scale[axis]);
        let params = json!({
            "name": "layer",
            "layer": layer,
            "anchors": anchors,
            "scaleX": scale[0],
            "scaleY": scale[1],
            "translateX": moved(0),
            "translateY": moved(1),
            "stepName": photocraft_engine::transform_cmds::TRANSFORM_PATH,
        });
        run_or_report(app, "path.transform", params);
        return;
    }
    let params = json!({
        "layers": layers,
        "rect": bounds,
        "scaleX": scale[0] * 100.0,
        "scaleY": scale[1] * 100.0,
        "reference": reference,
        // Named by the command: with background jobs on, the step lands after `run` returns, so a rename
        // here would rename the step before it.
        "stepName": photocraft_engine::transform_cmds::TRANSFORM_PATH,
    });
    run_or_report(app, "edit.transform", params);
}

/// The outlines of `layers` (shape layers) after `map`, for `SelectionOutline`.
fn layers_paths(app: &PhotocraftApp, layers: &[u64], map: impl Fn(&Path) -> Path) -> Vec<BezPath> {
    let Some(st) = app.session.active() else { return Vec::new() };
    layers
        .iter()
        .filter_map(|id| match &st.doc.layer(LayerId(*id))?.content {
            LayerContent::Shape(sh) => Some(bez_path(&map(&sh.path))),
            _ => None,
        })
        .collect()
}

/// A document path as the framework's outline takes it.
fn bez_path(path: &Path) -> BezPath {
    let mut out = BezPath::new();
    let point = |p: photocraft_geom::Point| Point::new(p.x, p.y);
    for sub in &path.subpaths {
        let Some(first) = sub.knots.first() else { continue };
        out.move_to(point(first.anchor));
        let n = sub.knots.len();
        let segments = if sub.closed { n } else { n - 1 };
        for i in 0..segments {
            let (a, b) = (&sub.knots[i], &sub.knots[(i + 1) % n]);
            out.curve_to(point(a.out_ctrl), point(b.in_ctrl), point(b.anchor));
        }
        if sub.closed {
            out.close_path();
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// The corner radius widgets

/// Do the widgets show with the current tool?
fn corners_show(app: &PhotocraftApp) -> bool {
    app.ui.transform.is_none()
        && !crate::vector_ui::shape_tool_paints_channel(app)
        // A Blur Gallery dialog's canvas presses are its pins': the handles would sit above them and edit the shape.
        && !crate::blur_pins::gallery_open(app)
        // They go with the path a click deselected (#27735).
        && !crate::vector_ui::shape_path_unselected(app)
        && match app.ui.tool {
            Tool::PathSelection | Tool::Rectangle | Tool::Triangle | Tool::Polygon | Tool::Star => true,
            Tool::Move => app.ui.tool_options.move_show_transform,
            _ => false,
        }
}

/// `[x, y, w, h]` with a positive size, or `None` for an empty or non-finite one.
fn normal_rect([x, y, w, h]: [f64; 4]) -> Option<[f64; 4]> {
    let (x, w) = if w < 0.0 { (x + w, -w) } else { (x, w) };
    let (y, h) = if h < 0.0 { (y + h, -h) } else { (y, h) };
    (w > 0.0 && h > 0.0 && [x, y, w, h].iter().all(|v| v.is_finite())).then_some([x, y, w, h])
}

/// A star's outer point `vertex` (between `prev` and `next`) as a corner widget: shown at radius `shown`, and stopping at
/// `most`, the largest outer radius the star draws. The widget's own most is what `fillet` allows, half of each side, so
/// its neighbours are put on the same two edges, far enough out that the half-side reach is `most`. A star whose outer
/// points take no radius gets neighbours on the vertex itself, which have no widget.
fn star_outer_corner(vertex: [f64; 2], prev: [f64; 2], next: [f64; 2], most: f64, shown: f64) -> CornerPoint {
    let unit = |to: [f64; 2]| {
        let (dx, dy) = (to[0] - vertex[0], to[1] - vertex[1]);
        let length = dx.hypot(dy);
        [dx / length, dy / length]
    };
    let (u1, u2) = (unit(prev), unit(next));
    let half = (u1[0] * u2[0] + u1[1] * u2[1]).clamp(-1.0, 1.0).acos() / 2.0;
    let reach = if most > 0.0 { 2.0 * most / half.tan() } else { 0.0 };
    let reach = if reach.is_finite() { reach } else { 0.0 };
    let along = |u: [f64; 2]| Point::new(vertex[0] + u[0] * reach, vertex[1] + u[1] * reach);
    CornerPoint::new(Point::new(vertex[0], vertex[1]), along(u1), along(u2), shown, CornerKind::Round)
}

/// A shape layer's live shape as a widget target, if it has corners: a rectangle's four, each with its own
/// radius; a polygon's top vertex, a star's outer points, or a triangle's three, sharing one.
fn corner_target(layer: u64, live: &LiveShape) -> Option<CornerTarget> {
    let at = |p: [f64; 2]| Point::new(p[0], p[1]);
    match *live {
        LiveShape::Rect { rect, radii } => {
            let [x, y, w, h] = normal_rect(rect)?;
            if !radii.iter().all(|r| r.is_finite()) {
                return None;
            }
            // Clockwise from the top left, as `radii` is.
            let v = [[x, y], [x + w, y], [x + w, y + h], [x, y + h]];
            let corners = (0..4).map(|i| CornerPoint::new(at(v[i]), at(v[(i + 3) % 4]), at(v[(i + 1) % 4]), radii[i], CornerKind::Round)).collect();
            Some(CornerTarget::new(layer, corners, true))
        }
        LiveShape::Polygon { rect, sides, star_ratio, corner_radius, inner_corner_radius, fills_box } => {
            let [x, y, w, h] = normal_rect(rect)?;
            if !(star_ratio.is_finite() && corner_radius.is_finite() && inner_corner_radius.is_finite()) {
                return None;
            }
            let sharp = shapes::regular_polygon(x, y, w, h, sides, star_ratio, fills_box);
            let sub = sharp.subpaths.first()?;
            let vertices: Vec<[f64; 2]> = sub.knots.iter().map(|k| [k.anchor.x, k.anchor.y]).collect();
            let n = vertices.len();
            // A plain polygon (every vertex rounds, so vertex 1 does) has one widget, at its first vertex: the
            // top one, or for an even side count the first one of the flat top edge (#13314). A star keeps one
            // at each outer point; its inner points stay sharp, so they have no widget.
            let star = !shapes::polygon_rounds_vertex(star_ratio, 1);
            // A star's outer points take what the whole edges leave after the inner arcs, as `round_star` draws
            // them: the widgets show that radius and stop at that most, not at half an edge.
            let star_limits = star.then(|| {
                let shown = shapes::star_corner_radii(sub, corner_radius, inner_corner_radius).0;
                (shapes::star_corner_radii(sub, 1e12, inner_corner_radius).0, shown)
            });
            let corners = (0..n)
                .filter(|&i| shapes::polygon_rounds_vertex(star_ratio, i))
                .take(if star { n } else { 1 })
                .map(|i| {
                    let (vertex, prev, next) = (vertices[i], vertices[(i + n - 1) % n], vertices[(i + 1) % n]);
                    match star_limits {
                        Some((most, shown)) => star_outer_corner(vertex, prev, next, most, shown),
                        None => CornerPoint::new(at(vertex), at(prev), at(next), corner_radius.max(0.0), CornerKind::Round),
                    }
                })
                .collect();
            Some(CornerTarget::new(layer, corners, false))
        }
        LiveShape::Triangle { rect, corner_radius } => {
            let [x, y, w, h] = normal_rect(rect)?;
            if !corner_radius.is_finite() {
                return None;
            }
            let sharp = shapes::triangle(x, y, w, h);
            let vertices: Vec<[f64; 2]> = sharp.subpaths.first()?.knots.iter().map(|k| [k.anchor.x, k.anchor.y]).collect();
            let n = vertices.len();
            let corners = (0..n)
                .map(|i| CornerPoint::new(at(vertices[i]), at(vertices[(i + n - 1) % n]), at(vertices[(i + 1) % n]), corner_radius.max(0.0), CornerKind::Round))
                .collect();
            Some(CornerTarget::new(layer, corners, false))
        }
        LiveShape::Ellipse { .. } | LiveShape::Line { .. } | LiveShape::ArrowLine { .. } => None,
    }
}

/// The corner widgets that show and take a press: [`live_corners`] without the layers a shape tool [`draws_over`].
pub(crate) fn corner_targets(app: &PhotocraftApp) -> Vec<CornerTarget> {
    let mut out = live_corners(app);
    out.retain(|t| !draws_over(app, LayerId(t.key)));
    out
}

/// The selected layers that are live shapes with corners, front first: the widget of the topmost shape wins a
/// press where two reach it. Empty when the tool shows no widgets. Hidden and locked layers are in it: the Rectangle's
/// right-click menu wasn't measured on them and goes by where their widgets would be.
pub(crate) fn live_corners(app: &PhotocraftApp) -> Vec<CornerTarget> {
    if !corners_show(app) {
        return Vec::new();
    }
    let Some(st) = app.session.active() else { return Vec::new() };
    let mut out: Vec<CornerTarget> = st
        .selected_layers()
        .iter()
        .copied()
        .filter_map(|id| {
            let l = st.doc.layer(id)?;
            let LayerContent::Shape(sh) = &l.content else { return None };
            corner_target(l.id.0, sh.live.as_ref()?)
        })
        .collect();
    // `selected_layers` lists bottom to top.
    out.reverse();
    out
}

/// The radius `radius` a polygon's drag may reach: at most the smallest maximum over all the vertices that round,
/// not only the one with a widget, so every corner rounds to the same radius. A star's is what `round_star` draws: the
/// whole edges less the inner arcs. Other shapes keep `radius`.
fn shared_radius(live: &LiveShape, radius: f64) -> f64 {
    let LiveShape::Polygon { rect, sides, star_ratio, inner_corner_radius, fills_box, .. } = *live else { return radius };
    let Some([x, y, w, h]) = normal_rect(rect) else { return radius };
    let Some(sub) = shapes::regular_polygon(x, y, w, h, sides, star_ratio, fills_box).subpaths.into_iter().next() else { return radius };
    if !shapes::polygon_rounds_vertex(star_ratio, 1) {
        return shapes::star_corner_radii(&sub, radius, inner_corner_radius).0;
    }
    let v: Vec<[f64; 2]> = sub.knots.iter().map(|k| [k.anchor.x, k.anchor.y]).collect();
    let n = v.len();
    let tightest = (0..n)
        .filter(|&i| shapes::polygon_rounds_vertex(star_ratio, i))
        .filter_map(|i| shapes::fillet(v[(i + n - 1) % n], v[i], v[(i + 1) % n], 1e12).map(|f| f.radius))
        .filter(|m| *m > 0.0)
        .fold(f64::INFINITY, f64::min);
    radius.min(tightest)
}

/// The sharp outline of a live shape that has corner widgets: the vertices its widgets round.
fn sharp_outline(live: &LiveShape) -> Option<Vec<[f64; 2]>> {
    let (path, rect) = match *live {
        LiveShape::Rect { rect, .. } => (None, rect),
        LiveShape::Polygon { rect, sides, star_ratio, fills_box, .. } => {
            let [x, y, w, h] = normal_rect(rect)?;
            (Some(shapes::regular_polygon(x, y, w, h, sides, star_ratio, fills_box)), rect)
        }
        LiveShape::Triangle { rect, .. } => {
            let [x, y, w, h] = normal_rect(rect)?;
            (Some(shapes::triangle(x, y, w, h)), rect)
        }
        LiveShape::Ellipse { .. } | LiveShape::Line { .. } | LiveShape::ArrowLine { .. } => return None,
    };
    match path {
        Some(path) => Some(path.subpaths.first()?.knots.iter().map(|k| [k.anchor.x, k.anchor.y]).collect()),
        None => {
            let [x, y, w, h] = normal_rect(rect)?;
            Some(vec![[x, y], [x + w, y], [x + w, y + h], [x, y + h]])
        }
    }
}

/// Is document point `p` inside the sharp outline (even-odd) of a selected live shape that has corner widgets
/// (as in [`live_corners`])? Its widgets sit inside that outline, however many a shape has.
pub(crate) fn inside_widget_shape(app: &PhotocraftApp, p: [f64; 2]) -> bool {
    if !corners_show(app) {
        return false;
    }
    let Some(st) = app.session.active() else { return false };
    st.selected_layers().iter().filter_map(|id| st.doc.layer(*id)).any(|l| {
        let LayerContent::Shape(sh) = &l.content else { return false };
        let Some(v) = sh.live.as_ref().and_then(sharp_outline) else { return false };
        let mut inside = false;
        for (i, a) in v.iter().enumerate() {
            let b = v[(i + 1) % v.len()];
            if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0] {
                inside = !inside;
            }
        }
        inside
    })
}

/// The live shape `live` with the radii `radii` (one per widget corner), as a document path.
fn rounded_path(live: &LiveShape, radii: &[f64]) -> Option<Path> {
    match *live {
        LiveShape::Rect { rect, .. } => {
            let [x, y, w, h] = normal_rect(rect)?;
            let at = |i: usize| radii.get(i).copied().unwrap_or(0.0);
            Some(shapes::rounded_rect(x, y, w, h, [at(0), at(1), at(2), at(3)]))
        }
        LiveShape::Polygon { rect, sides, star_ratio, inner_corner_radius, fills_box, .. } => {
            let corner_radius = shared_radius(live, radii.first().copied().unwrap_or(0.0));
            Some(shapes::live_path(&LiveShape::Polygon { rect, sides, star_ratio, corner_radius, inner_corner_radius, fills_box }))
        }
        LiveShape::Triangle { rect, .. } => Some(shapes::live_path(&LiveShape::Triangle { rect, corner_radius: radii.first().copied().unwrap_or(0.0) })),
        LiveShape::Ellipse { .. } | LiveShape::Line { .. } | LiveShape::ArrowLine { .. } => None,
    }
}

/// The widgets of the selected live shapes, the radii a drag commits, and the outlines it proposes.
fn show_widgets(app: &mut PhotocraftApp, ui: &mut egui::Ui, rect: egui::Rect) {
    let targets = corner_targets(app);
    let Some(salt) = salt(app) else { return };
    if targets.is_empty() {
        return;
    }
    let out = CornerWidgets::new(CORNERS_LABEL, Bind::given(targets.clone())).id_salt((CORNERS_LABEL, salt)).show_at(ui, rect);
    // Only this pass's events count: a second pass of the frame sees its own, so a commit is run once.
    let key = match out.edit.events.ended() {
        Some(EditEvent::Commit { id, .. }) => Some(format!("corner-radius-{}", id.0)),
        Some(EditEvent::Set { .. }) => Some(format!("corner-radius-{}", app.ui.alloc_id())),
        _ => None,
    };
    if let Some(key) = key {
        commit_corners(app, &targets, out.change.as_ref(), &key);
        return;
    }
    let Some(shown) = out.edit.shown.as_ref().and_then(|shown| shown.same()) else { return };
    let Some(st) = app.session.active() else { return };
    let paths: Vec<BezPath> = shown
        .iter()
        .zip(&targets)
        .filter_map(|(now, was)| {
            let radii: Vec<f64> = now.corners.iter().map(|c| c.radius).collect();
            let before: Vec<f64> = was.corners.iter().map(|c| c.radius).collect();
            if radii == before {
                return None;
            }
            let LayerContent::Shape(sh) = &st.doc.layer(LayerId(now.key))?.content else { return None };
            rounded_path(sh.live.as_ref()?, &radii).map(|p| bez_path(&p))
        })
        .collect();
    if !paths.is_empty() {
        SelectionOutline::solid(CORNERS_OUTLINE_LABEL, &paths).show_at(ui, rect);
    }
}

/// One `shape.edit` per changed target, all under `key` so they are one History step: `radii` for a
/// rectangle, `cornerRadius` for a polygon or a triangle. A click without movement reports no change and runs nothing.
fn commit_corners(app: &mut PhotocraftApp, targets: &[CornerTarget], change: Option<&craft::draw::ui::corner::CornerEdit>, key: &str) {
    let Some(change) = change else { return };
    for edit in &change.targets {
        let Some(target) = targets.iter().find(|t| t.key == edit.key) else { continue };
        let radii = &edit.radii;
        let mut params = if target.individual {
            json!({"layer": edit.key, "radii": radii, "coalesce": key})
        } else {
            // A polygon's one widget stands for every corner, so the radius is capped at the tightest one's.
            let live = app.session.active().and_then(|st| st.doc.layer(LayerId(edit.key))).and_then(|layer| match &layer.content {
                LayerContent::Shape(sh) => sh.live.clone(),
                _ => None,
            });
            let radius = radii.first().copied().unwrap_or(0.0);
            let radius = live.as_ref().map_or(radius, |live| shared_radius(live, radius));
            // Capped back to the radius the layer already has: nothing changed, so no History step.
            let current = match live {
                Some(LiveShape::Polygon { corner_radius, .. } | LiveShape::Triangle { corner_radius, .. }) => Some(corner_radius),
                _ => None,
            };
            if current == Some(radius) {
                continue;
            }
            json!({"layer": edit.key, "cornerRadius": radius, "coalesce": key})
        };
        // #13300 measures Properties, not this widget: declare the unchanged canvas label explicitly.
        let polygon = app.session.active().and_then(|st| st.doc.layer(LayerId(edit.key))).is_some_and(|layer| match &layer.content {
            LayerContent::Shape(sh) => matches!(sh.live.as_ref(), Some(LiveShape::Polygon { star_ratio, .. }) if *star_ratio >= 1.0),
            _ => false,
        });
        if polygon {
            params["historyName"] = json!("Edit Shape");
        }
        if !run_or_report(app, "shape.edit", params) {
            break;
        }
    }
}

/// Runs `command`; on an error the status line shows it. Whether it succeeded.
fn run_or_report(app: &mut PhotocraftApp, command: &str, params: serde_json::Value) -> bool {
    match app.run(command, params) {
        Ok(_) => true,
        Err(e) => {
            app.ui.status = e;
            app.ui.status_error = true;
            false
        }
    }
}
