//! The Move tool on the canvas host: a drag moves the selected layers, or from inside a selection the selected
//! pixels (they float until dropped), and a press on empty canvas with Auto-Select draws the layer
//! marquee. The same tool is the ⌘ stand-in of every family that refuses ⌘ (`StandInKey::Command`).
//!
//! The tool's state is [`MoveTool`], kept in `app.canvas_tools.mover`. [`MoveRun`] pairs it with the
//! pass's [`ToolScope`] and is the `CanvasTool` the host runs. `tools::run` takes `app.canvas_tools`
//! for the pass, so code outside a pass reads the state through the queries of [`MoveTool`], and a
//! method of [`MoveRun`] never reads `app.canvas_tools.mover` through the app.

use super::{FamilyTool, ToolScope};
use crate::PhotocraftApp;
use crate::canvas::document_display::CanvasHost;
use crate::canvas::snap_ui;
use crate::move_mods::DragOf;
use crate::move_ui::inside_selection;
use crate::state::Tool;
use craft::behavior::geometry::{ConstrainStyle, Directions, EqualGap, MoveGesture, SnapKinds, SnapLine, SnapTargets, across_axis};
use craft::behavior::kurbo::{self, Point};
use craft::behavior::{Axis, CancelReason, CanvasView, Cursor, CursorIcon, PaintedCursor, PointerGlyph};
use craft::keymap::{Chord, Key, Mods};
use craft::ui::canvas::{CanvasTool, Snap, ToolAction, ToolClaims, ToolContext, ToolKey, ToolPath, ToolPointer};
use craft::ui::canvas_controls::Measure;
use craft::ui::dialog::DialogId;
use craft::ui::primitives::{Draw, PaintShape, StrokeColor, StrokeWidth};
use craft::ui::runtime::env::{Label, Units};
use photocraft_engine::float_cmds::Floating;
use photocraft_engine::snap::{PointTypeGuides, point_type_guides};
use serde_json::json;

/// What a press of the Move tool started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// The selected layers follow the pointer.
    Layers,
    /// The selected pixels float and follow the pointer.
    Pixels,
    /// The layer marquee (Auto-Select on empty canvas, or a locked-only hit).
    Marquee,
    /// The press met a locked layer: nothing moves, and the first drag shows the message.
    Refused,
    /// The press met one locked layer whose drag runs to the release (`move_lock::released_drag`, #19855), or a
    /// lone Background whose drag can reach another document (#27054): nothing moves, the drag shows where the box would snap
    /// (with a gesture), and the release shows the message.
    LockedDrag,
    /// A single Background can show an offset and offer conversion on release without moving.
    Background(crate::move_lock::BackgroundTarget),
}

/// The gesture in progress, from the press to the release.
struct Run {
    kind: Kind,
    /// The ⇧ lock over the pointer's travel; `None` for a marquee or a refused press.
    gesture: Option<MoveGesture>,
    /// The press, in document units.
    start: [f64; 2],
    /// The moved layers' (or selected pixels') box at the press, in document units, as it snaps.
    box_rect: Option<[f64; 4]>,
    /// The box the moved layers show at the press, a shape's stroke included: what the ⌥-drag's distances run between.
    shown_rect: Option<[f64; 4]>,
    /// The baseline origin and fractional glyph edges for a single moving point-type layer.
    type_guides: Option<PointTypeGuides>,
    /// The whole-pixel offset so far, as a vector.
    delta: [f64; 2],
    /// The same offset as the release commits it.
    offset: (i32, i32),
    /// The pointer left its press ([`MoveGesture::left_press`]): a press that never does is a click and moves nothing.
    moved: bool,
    /// The selection travels with a floating piece or with native colour samples.
    moves_selection: bool,
    /// The refusal message was shown.
    prompted: bool,
    /// The refused drag would have moved whole layers (one from outside the selection, or a ⌘ stand-in), so the alert
    /// ignores the locks of the selected pixels, as `move_lock::blocked` does.
    whole_layers: bool,
    /// The float at the press of a pixels drag (an ⌥-drag drops it and floats a copy).
    floating_before: Option<Floating>,
    /// Auto-Select (or a ⌘-click) made another layer active at the press: the drag shows the solid arrowhead, not
    /// the hollow one of a drag of the layer that was already active.
    picked: bool,
    /// The guides of a locked drag's box at its last offset, kept on the canvas while the alert is open.
    lines: Vec<SnapLine>,
    /// The drag moves a Background that moves in its colour mode (#19857): no snapping and no smart guides.
    unsnapped: bool,
    /// The boards outlined in the Smart Guides colour while a dragged board lines up with another (#25459).
    boards: Vec<[f64; 4]>,
    /// The lone Background under the press, with its document: it stays put here, but a release over another
    /// document copies it (#27054).
    background: Option<(photocraft_doc::DocId, photocraft_doc::LayerId)>,
}

impl Run {
    fn plain(kind: Kind, start: [f64; 2]) -> Self {
        Run {
            kind,
            gesture: None,
            start,
            box_rect: None,
            shown_rect: None,
            type_guides: None,
            delta: [0.0; 2],
            offset: (0, 0),
            moved: false,
            moves_selection: kind == Kind::Pixels,
            prompted: false,
            whole_layers: false,
            floating_before: None,
            picked: false,
            lines: Vec::new(),
            unsnapped: false,
            boards: Vec::new(),
            background: None,
        }
    }
}

/// What releasing a refused drag in its own document opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LockedRelease {
    /// The offer to convert the Background.
    Offer(crate::move_lock::BackgroundTarget),
    /// The alert that the layer is locked.
    Alert,
}

/// A whole-layer drag, for the panels' layer transfer (`layer_transfer::{move_drag, arm_move_transfer}`).
pub(crate) struct MoveLayerDrag {
    /// The press, in document space.
    pub start: [f64; 2],
    /// The float captured at the press of a selected-pixels drag; `None` for whole layers.
    pub floating_before: Option<Floating>,
    /// The drag moves the selected pixels (they float with it), not whole layers.
    pub moves_selection: bool,
    /// The lone Background the drag copies to another document, with its own document, whatever the press
    /// did to the layer selection.
    pub background: Option<(photocraft_doc::DocId, photocraft_doc::LayerId)>,
    /// What that Background's drag opens when it comes back to its own document (`None`: nothing).
    pub locked: Option<LockedRelease>,
}

/// The Move tool's state between passes.
#[derive(Default)]
pub(crate) struct MoveTool {
    run: Option<Run>,
    /// A press handed over and waiting for its drag: Rotate View's drags, and the Artboard tool's press inside a
    /// board.
    pending_drag: Option<PendingDrag>,
    /// A locked drag's guides on the canvas it ran on (its document and window, which a tab opened before it does not
    /// change), shown there until its alert closes (#19855).
    held: Option<(CanvasKey, DialogId, Vec<SnapLine>)>,
}

/// A handed-over press that becomes the Move tool's own press at its first drag, for Rotate View's press. The Artboard
/// tool's press stays pending through any drag that has not left the press ([`leaves_press`]) and becomes the Move
/// tool's own press only once the pointer has left it.
struct PendingDrag {
    /// The press, in document units.
    at: [f64; 2],
    mods: Mods,
    /// A double-click release resets the view's rotation: Rotate View keeps its own double-click.
    resets_rotation: bool,
}

impl MoveTool {
    /// The live whole-pixel offset of a layer or pixels drag: `Some((0, 0))` from the press, `None` otherwise.
    pub(crate) fn offset(&self) -> Option<(i32, i32)> {
        self.run.as_ref().filter(|r| matches!(r.kind, Kind::Layers | Kind::Pixels)).map(|r| r.offset)
    }

    /// The boards outlined while a dragged board lines up with another, in document units (#25459).
    #[cfg(test)]
    pub(crate) fn board_outlines(&self) -> &[[f64; 4]] {
        self.run.as_ref().map_or(&[], |r| r.boards.as_slice())
    }

    /// Whether any Move gesture runs (a drag, the layer marquee or a refused press).
    pub(crate) fn dragging(&self) -> bool {
        self.run.is_some()
    }

    /// Takes over a press another tool handed over at `at` with `mods` held (the Artboard tool's press inside a
    /// board, #19827): a drag that leaves the press ([`leaves_press`]) starts the Move tool's press there, and a release
    /// with no such drag is a click ([`click_handed_over`]).
    pub(crate) fn take_over(&mut self, at: [f64; 2], mods: Mods) {
        self.run = None;
        self.pending_drag = Some(PendingDrag { at, mods, resets_rotation: false });
    }

    /// A Move press is still being handled, including a Rotate View press waiting to become a drag.
    pub(crate) fn has_active_press(&self) -> bool {
        self.dragging() || self.pending_drag.is_some()
    }

    /// Whether an active drag carries selected pixels. A pending press has not chosen a target yet.
    pub(crate) fn drag_moves_selection(&self) -> Option<bool> {
        self.run.as_ref().map(|run| run.moves_selection)
    }

    /// The layers' press box and the drag offset so far, including a Background held for conversion.
    pub(crate) fn dragged_box(&self) -> Option<([f64; 4], [f64; 2])> {
        let r = self.run.as_ref().filter(|r| matches!(r.kind, Kind::Layers | Kind::LockedDrag | Kind::Background(_)))?;
        Some((r.box_rect?, r.delta))
    }

    /// [`Self::dragged_box`] as the layers show, a shape's stroke included.
    pub(crate) fn dragged_shown_box(&self) -> Option<([f64; 4], [f64; 2])> {
        let (_, delta) = self.dragged_box()?;
        Some((self.run.as_ref()?.shown_rect?, delta))
    }

    /// The drag under way when another document can take it: it moves layers or selected pixels, or it holds the lone
    /// Background.
    pub(crate) fn layer_drag(&self) -> Option<MoveLayerDrag> {
        let r = self.run.as_ref().filter(|r| matches!(r.kind, Kind::Layers | Kind::Pixels) || r.background.is_some())?;
        let locked = match r.kind {
            Kind::Background(target) => Some(LockedRelease::Offer(target)),
            Kind::LockedDrag => Some(LockedRelease::Alert),
            _ => None,
        };
        Some(MoveLayerDrag {
            start: r.start,
            floating_before: r.floating_before.clone(),
            moves_selection: r.kind == Kind::Pixels,
            background: r.background,
            locked,
        })
    }
}

/// The Move family's tool for a pass (`tools::run`), and the ⌘ stand-in of the families that refuse ⌘.
pub(crate) fn tool<'a>(scope: &'a ToolScope<'a>, state: &'a mut MoveTool, host: CanvasHost, drag_only: bool, pass_snap: Option<&'a Snap>) -> FamilyTool<'a> {
    Box::new(MoveRun { scope, state, host, drag_only, pass_snap, refresh_snap: false })
}

/// A canvas by its document and window: unlike its tab index, they stay when a tab opens before it.
type CanvasKey = (photocraft_doc::DocId, Option<u64>);

/// The document and window of canvas `host`.
fn canvas_of(app: &PhotocraftApp, host: CanvasHost) -> Option<CanvasKey> {
    app.session.documents().get(host.idx).map(|st| (st.doc.id, host.window))
}

/// The Move tool as the host runs it: the pass's scope over the app, and the tool's own state.
/// ↩ drops pixels left floating by a move.
const DROP_KEYS: &[Chord] = &[Chord::plain(Key::Enter)];

fn floating(app: &PhotocraftApp) -> bool {
    app.session.active().is_some_and(|st| photocraft_engine::float_cmds::floating(st).is_some())
}

pub(crate) struct MoveRun<'a> {
    scope: &'a ToolScope<'a>,
    state: &'a mut MoveTool,
    /// The canvas of this pass.
    host: CanvasHost,
    drag_only: bool,
    pass_snap: Option<&'a Snap>,
    /// A deferred press ran after the canvas already built this pass's targets.
    refresh_snap: bool,
}

/// Auto-Select's pick moved the active layer: the Layers panel's reveal honours it (`layer_reveal`).
fn note_move_pick(app: &mut PhotocraftApp, active_before: Option<photocraft_doc::LayerId>) {
    let active_after = app.session.active().and_then(|st| st.active_layer);
    if active_after != active_before {
        app.move_pick = active_after.map(|id| (id, app.session.active_layer_changes()));
    }
}

fn rect4(r: photocraft_geom::Rect) -> [f64; 4] {
    [f64::from(r.x0), f64::from(r.y0), f64::from(r.x1), f64::from(r.y1)]
}

fn inside_document(app: &PhotocraftApp, [x, y]: [f64; 2]) -> bool {
    app.session.active().is_some_and(|state| {
        let size = state.doc.size;
        (0.0..f64::from(size.width)).contains(&x) && (0.0..f64::from(size.height)).contains(&y)
    })
}

/// `p` is an empty spot of an artboard: the board is the topmost visible layer there, and Auto-Select picks nothing (it
/// picks type anywhere inside its text's bounds).
fn on_empty_board(app: &PhotocraftApp, [x, y]: [f64; 2]) -> bool {
    use photocraft_engine::pick_cmds::{layers_at, move_auto_select_target};
    let (x, y) = (x.floor() as i32, y.floor() as i32);
    app.session.active().filter(|st| st.doc.has_artboards()).is_some_and(|st| {
        layers_at(&st.doc, x, y).first().and_then(|id| st.doc.layer(*id)).is_some_and(|l| l.artboard().is_some())
            && move_auto_select_target(&st.doc, x, y, false).is_none()
    })
}

/// The box of what a drag moves, where it is at the press: the selected pixels' outline (the float's
/// piece once cut), else the union of the boxes what moves snaps by: a group carries its layers and linked layers go
/// along.
fn moving_box(app: &PhotocraftApp, pixels: bool) -> Option<[f64; 4]> {
    let st = app.session.active()?;
    if pixels {
        let sel = st.doc.selection.as_ref()?;
        let b = photocraft_engine::float_cmds::floating(st).map_or_else(
            || sel.content_bounds(),
            |f| {
                let (outline, (dx, dy)) = f.outline_at_offset();
                outline.unwrap_or(sel).content_bounds().translate(dx, dy)
            },
        );
        return (!b.is_empty()).then(|| rect4(b));
    }
    if let Some(target) = crate::move_ui::channel_target(app) {
        if st.doc.selection.is_none()
            && let photocraft_engine::channel_transform::channel_move::MoveTarget::Color(id, _) = target
        {
            return crate::snap_ui::tree_rect(&st.doc, id);
        }
        return target.bounds(&st.doc).filter(|b| !b.is_empty()).map(rect4);
    }
    layers_box(st, crate::snap_ui::snapping_rect)
}

/// The union of what `rect` gives for each layer a drag moves.
fn layers_box(st: &photocraft_engine::DocState, rect: fn(&photocraft_doc::Document, photocraft_doc::LayerId) -> Option<[f64; 4]>) -> Option<[f64; 4]> {
    let movers = photocraft_engine::layer_multi_cmds::move_targets(&st.doc, st.selected_layers());
    photocraft_engine::snap::union(movers.into_iter().filter_map(|id| rect(&st.doc, id)))
}

fn moving_type_guides(app: &PhotocraftApp) -> Option<PointTypeGuides> {
    if crate::move_ui::moves_isolated_samples(app) {
        return None;
    }
    let st = app.session.active()?;
    let movers = photocraft_engine::layer_multi_cmds::move_targets(&st.doc, st.selected_layers());
    let [id] = movers.as_slice() else { return None };
    point_type_guides(&st.doc, st.doc.layer(*id)?)
}

/// Picks the layer under `p` as Auto-Select does, and says whether another layer became the active one and whether the
/// Layers panel filter refused the pick, which leaves nothing selected.
fn pick_under(app: &mut PhotocraftApp, p: [f64; 2], mods: Mods, mode: &str, auto: bool) -> (bool, bool) {
    let target = app.ui.tool_options.move_target.clone();
    let active_before = app.session.active().and_then(|st| st.active_layer);
    let revealed = crate::layer_reveal::mark(app);
    // After Show Previous / Next Layer Boundary a plain Auto-Select click picks the layer the outline shows (#18432).
    let plain_auto = app.ui.tool_options.move_auto_select && !mods.cmd && mode == "replace" && target == "layer";
    let pick = match plain_auto.then(|| crate::move_hover::cycled_layer(app, p)).flatten() {
        Some(layer) => app.run("layer.select", json!({"layer": layer.0, "mode": "replace"})),
        None => app.run("layer.pickAt", json!({"x": p[0], "y": p[1], "target": target, "mode": mode, "moveAutoSelect": auto})),
    };
    let refused = pick.is_ok() && crate::layer_filter_ui::settle::refuse_hidden_pick(app);
    let picked = app.session.active().and_then(|st| st.active_layer) != active_before;
    note_move_pick(app, active_before);
    crate::layer_reveal::file(app, revealed);
    (picked, refused)
}

/// A press the Artboard tool handed over at `p` and that ended without a drag: Auto-Select picks the layer there, as a
/// click of the Move tool does (#33046). An empty part of the board picks nothing and keeps the layer selection.
pub(crate) fn click_handed_over(app: &mut PhotocraftApp, p: [f64; 2], mods: Mods) {
    if app.ui.tool_options.move_auto_select == mods.cmd || crate::move_ui::moves_selected_pixels_with(app, Tool::Move) {
        return;
    }
    let target = app.ui.tool_options.move_target.clone();
    let probe = app.run("layer.pickAt", json!({"x": p[0], "y": p[1], "target": target, "select": false, "moveAutoSelect": true}));
    if probe.is_ok_and(|v| !v["layer"].is_null()) {
        pick_under(app, p, mods, if mods.shift { "toggle" } else { "replace" }, true);
    }
}

/// Whether a pointer that went down at `press` and is now at `to` has left its press, by the Move gesture's own rule
/// ([`MoveGesture::left_press`]): half a document pixel or more on either axis, at any zoom. `slop` (the pointer's, in
/// screen points) sets the gesture's other distances, not this one. A press the pointer has not left is a click.
fn leaves_press(press: [f64; 2], to: [f64; 2], mods: Mods, zoom: f64, slop: f64) -> bool {
    let style = ConstrainStyle::new(slop, slop);
    let mut gesture = MoveGesture::press(&style, Point::new(press[0], press[1]), mods, Directions::Eight);
    gesture.follow(Point::new(to[0], to[1]), mods, zoom);
    gesture.left_press()
}

/// The offset Snap To adds to a drag of `run` by `delta` that ended in one pass, found as the host's pass finds it
/// for a held drag (`follow`): the moving box or the type's guides onto the targets within the snap reach of `view`,
/// with the modifiers `mods` held at the release. Zero where the drag snaps to nothing, and with Snap off or suspended.
fn snap_at_release(app: &PhotocraftApp, run: &Run, view: &CanvasView, delta: kurbo::Vec2, mods: Mods) -> kurbo::Vec2 {
    if let Some(guides) = &run.type_guides {
        return snap_moving_type(app, view, guides, run.box_rect, delta, mods).0;
    }
    let (Some(idx), Some(b)) = (app.session.active_index(), run.box_rect.filter(|_| !run.unsnapped)) else { return kurbo::Vec2::ZERO };
    let options = snap_ui::options(app, app.session.documents().get(idx).map(|st| st.doc.id));
    let reach = craft::ui::canvas::snap_tolerance(view, mods, craft::keymap::Platform::current(), options.suspend, false).filter(|_| options.on);
    let Some(reach) = reach else { return kurbo::Vec2::ZERO };
    // The live drag of one layer also snaps to the box it started from.
    let start = (run.kind == Kind::Layers).then_some(b);
    let targets = snap_ui::move_snap_targets(app, idx, options, run.kind == Kind::Pixels, start);
    targets.snap_rect_of(kurbo::Rect::new(b[0], b[1], b[2], b[3]) + delta, reach, SnapKinds::ALL).0
}

/// A press the Artboard tool handed over at `press` that the host ended, in the pass that handed it over, at `to`
/// away from it: the drag and the release the Move tool never saw. `mods` are the modifiers of the press, which pick
/// and copy, and `release_mods` those of the release, which lock the drag and suspend its snapping. A release that has
/// not left the press ([`leaves_press`]) is a click ([`click_handed_over`]), and leaves floating pixels as they are. Else
/// the press starts the Move tool's own press, and the drag to `to` ends as the release of a held one does
/// (`MoveRun::release`): one Move step by the offset, snapped to the targets within reach of `view` as the held drag
/// is, a marquee, or the lock's message. The smart guides and measures of the host's pass are not drawn: nothing shows
/// a drag that is over.
pub(crate) fn drag_handed_over(app: &mut PhotocraftApp, press: [f64; 2], to: [f64; 2], mods: Mods, release_mods: Mods, view: &CanvasView, slop: f64) {
    let zoom = view.zoom;
    if !leaves_press(press, to, release_mods, zoom, slop) {
        click_handed_over(app, press, mods);
        return;
    }
    let style = ConstrainStyle::new(slop, slop);
    let press_zoom = (zoom * f64::from(app.canvas_ppp())) as f32;
    let (_, run) = press_at(app, view, press, press_zoom, mods, style);
    let Some(mut run) = run else { return };
    let (left_press, delta) = match run.gesture.as_mut() {
        Some(gesture) => {
            gesture.follow(Point::new(to[0], to[1]), release_mods, zoom);
            (gesture.left_press(), gesture.value().delta)
        }
        None => (false, kurbo::Vec2::ZERO),
    };
    match run.kind {
        Kind::Marquee => {
            crate::move_box::drag_to(app, to, false);
            crate::move_box::release(app, to, false);
        }
        Kind::Refused => {
            if run.whole_layers {
                crate::move_lock::prompt_whole_layers(app);
            } else {
                crate::move_lock::prompt(app);
            }
        }
        // A locked drag with no guides moves nothing and shows its message once the pointer has left the press.
        Kind::LockedDrag => {
            if left_press || run.gesture.is_none() {
                if run.whole_layers {
                    crate::move_lock::prompt_whole_layers(app);
                } else {
                    crate::move_lock::prompt(app);
                }
            }
        }
        Kind::Background(target) => {
            if left_press && crate::move_lock::background_target(app) == Some(target) {
                crate::dialogs::move_background_prompt::open(app, target);
            }
        }
        Kind::Layers | Kind::Pixels => {
            let whole = |v: f64| v.round().clamp(-1e7, 1e7) as i32;
            let delta = if left_press { delta + snap_at_release(app, &run, view, delta, release_mods) } else { delta };
            let (dx, dy) = if left_press { (whole(delta.x), whole(delta.y)) } else { (0, 0) };
            if left_press && run.kind == Kind::Layers {
                crate::move_mods::moved(app, delta.hypot() * zoom);
            }
            // Asked before the move is recorded, after the ⌥ copy of `moved`.
            let copy_on_top = crate::move_mods::copy_on_top(app);
            if run.kind == Kind::Layers {
                if left_press {
                    crate::move_ui::finish(app, f64::from(dx), f64::from(dy));
                } else {
                    app.move_preview = None;
                }
            } else if !left_press {
                let _ = app.run("select.drop", json!({}));
            } else if (dx, dy) != (0, 0)
                && let Err(e) = app.run("select.float", json!({"dx": dx, "dy": dy}))
            {
                app.ui.status = e;
                app.ui.status_error = true;
            }
            if run.kind == Kind::Pixels {
                app.move_preview = None;
            }
            crate::move_mods::finish(app, copy_on_top);
        }
    }
}

/// The zoom of the canvas `cx` is in this pass, as the app keeps a view's zoom (`1.0` is 100 %): the view that was
/// pressed, which is not the front view until the pass ends.
fn pressed_zoom(cx: &ToolContext<'_>) -> f32 {
    let Some(space) = cx.space() else { return 1.0 };
    let ppp = if space.pixels_per_point.is_finite() && space.pixels_per_point > 0.0 { space.pixels_per_point } else { 1.0 };
    (space.view.zoom * f64::from(ppp)) as f32
}

/// The press at `p` on the canvas showing `view` at `zoom`: Auto-Select's pick, the refusals, then the kind of drag it starts.
fn press_at(
    app: &mut PhotocraftApp,
    view: &craft::behavior::CanvasView,
    p: [f64; 2],
    zoom: f32,
    mods: Mods,
    style: ConstrainStyle,
) -> (ToolAction, Option<Run>) {
    // The Cmd stand-in for a painting tool, or the Move tool itself.
    let standing_in = app.ui.tool != Tool::Move;
    // A selection tool's ⌘ press that moves the layer is refused on a locked layer before any pick or marquee
    // (production's `command_moves_layer` check in tool_input.rs `tool_event_with_view`). With the tools on which ⌘ is
    // the Move tool, the press picks the layer under the pointer first and the lock check below refuses only a move.
    if standing_in && super::family(app.ui.tool) == super::Family::Selection && crate::move_lock::blocked(app, true) {
        let mut run = Run::plain(Kind::Refused, p);
        run.whole_layers = true;
        return (ToolAction::Claimed, Some(run));
    }
    let marquee = |app: &mut PhotocraftApp, add: bool, auto: bool, clear: bool| {
        crate::move_box::begin(app, p, zoom, add, auto, clear);
        (ToolAction::Claimed, Some(Run::plain(Kind::Marquee, p)))
    };
    // A press inside the selection keeps the active layer and drags its selected pixels. One outside it is an ordinary
    // press: it picks as without a selection, and its drag moves whole layers and takes the selection along (#27053).
    // With no active layer (after Deselect Layers) a press inside the selection has none to keep: it picks like one outside,
    // and the picked layer's selected pixels float.
    let in_selection = inside_selection(app, p);
    let keep_target = crate::move_ui::press_keeps_target(app, in_selection);
    let outside = !keep_target && !in_selection && app.session.active().is_some_and(|st| st.doc.selection.is_some());
    let mut pixels_now = keep_target && crate::move_ui::floats_selected_pixels_with(app, Tool::Move);
    let mut picked = false;
    // A press that doesn't drag the floating piece drops it first.
    if !pixels_now && app.session.active().is_some_and(|st| photocraft_engine::float_cmds::floating(st).is_some()) {
        let _ = app.run("select.drop", json!({}));
    }
    // Auto-Select (or ⌘-click while it is off) picks the layer under the pointer first, not when
    // the selected pixels move. A stand-in keeps the ordinary point-pick behaviour, and takes
    // Auto-Select as it is set, as in Photoshop: the ⌘ that summons it doesn't turn it round too
    // (#9619). Only in the Move tool itself does ⌘ flip the option.
    let flip = mods.cmd && !standing_in;
    // The pick skips the locked Background, but a plain drag on the only Background still offers its conversion
    // through the lock route below, as with Auto-Select off (#24802).
    let converts = !standing_in && mods == Mods::NONE && crate::move_lock::background_target(app).is_some() && inside_document(app, p);
    // A press on the line of the transform controls' box is on what the box frames, whatever pixel lies under it
    // (#28324) and whatever modifiers are held: ⌘ with Auto-Select off, Shift and ⌥ act on the framed layers too.
    let on_controls = !standing_in && crate::canvas::on_transform_controls_line(app, view, p);
    if !keep_target && !converts && !on_controls && app.ui.tool_options.move_auto_select != flip {
        let target = app.ui.tool_options.move_target.clone();
        let auto = !standing_in;
        let mode = if !mods.shift {
            "replace"
        } else if auto {
            "toggle"
        } else {
            "add"
        };
        let probe = app.run("layer.pickAt", json!({"x": p[0], "y": p[1], "target": target, "select": false, "moveAutoSelect": auto}));
        if probe.as_ref().is_ok_and(|v| v["layer"].is_null()) {
            // A board's own spot picks nothing (#18150): the Move that ⌘ summons draws its marquee there, as over an
            // empty spot, instead of dragging the selected board or layers (#12590).
            let empty = if standing_in { crate::move_box::empty_or_board_at(app, p) } else { crate::move_box::empty_at(app, p) };
            if empty || auto {
                if !empty {
                    // A locked-only hit starts a marquee (#4058). Shift preserves the base selection for its additive marquee.
                    if !mods.shift {
                        let _ = app.run("select.deselectLayers", json!({}));
                    }
                }
                return marquee(app, mods.shift, auto, auto && !empty);
            }
        } else {
            let locked_hit = !auto
                && probe.as_ref().ok().and_then(|v| v["layer"].as_u64()).is_some_and(|id| {
                    app.session.active().is_some_and(|st| {
                        let id = photocraft_doc::LayerId(id);
                        let locks = photocraft_engine::layer_multi_cmds::move_locks(&st.doc, id);
                        locks.position || locks.all || st.doc.is_background(id)
                    })
                });
            let (now, refused) = pick_under(app, p, mods, mode, auto);
            picked = now;
            if refused {
                return (ToolAction::Done, None);
            }
            if locked_hit {
                return marquee(app, mods.shift, false, false);
            }
        }
    }
    // A press inside the selection that picked a layer floats the picked layer's selected pixels.
    if picked && in_selection {
        pixels_now = crate::move_ui::floats_selected_pixels_with(app, Tool::Move);
    }
    // A locked layer: no drag, and the message once the pointer moves, or on release for the drag of one locked layer,
    // which still snaps and reads its offset where Smart Guides would show it (#19855).
    // Outside the selection the drag moves whole layers, so only their own locks count.
    if crate::move_lock::blocked(app, standing_in || outside) {
        // Offer conversion only on the lock-refusal route, after Auto-Select could have started a marquee.
        if !standing_in
            && mods == Mods::NONE
            && let Some(target) = crate::move_lock::background_target(app)
            && inside_document(app, p)
        {
            let mut run = Run::plain(Kind::Background(target), p);
            run.gesture = Some(MoveGesture::press(&style, Point::new(p[0], p[1]), mods, Directions::Eight));
            run.box_rect = moving_box(app, false);
            return (ToolAction::Claimed, Some(run));
        }
        let Some(guides) = crate::move_lock::released_drag(app, standing_in) else {
            let mut run = Run::plain(Kind::Refused, p);
            run.whole_layers = standing_in || outside;
            return (ToolAction::Claimed, Some(run));
        };
        let mut run = Run::plain(Kind::LockedDrag, p);
        run.whole_layers = standing_in || outside;
        if guides {
            run.gesture = Some(MoveGesture::press(&style, Point::new(p[0], p[1]), mods, Directions::Eight));
            run.box_rect = moving_box(app, false);
        }
        return (ToolAction::Claimed, Some(run));
    }

    if mods.alt && crate::move_ui::native_copy_unsupported(app) {
        app.ui.status = crate::move_ui::COPY_SET_DRAG_UNSUPPORTED.into();
        app.ui.status_error = true;
        return (ToolAction::Done, None);
    }
    // ⌥ copies the layers, which Indexed Color, Bitmap and Multichannel documents refuse: the drag must not move the
    // original instead (#27888).
    let copy_refused = mods.alt
        && crate::move_ui::channel_target(app).is_none()
        && !pixels_now
        && app.session.active().is_some_and(|st| !st.selected_layers().is_empty())
        && app.session.disabled_reason("layer.duplicate").is_some();
    if copy_refused {
        return (ToolAction::Claimed, Some(Run::plain(Kind::Refused, p)));
    }
    let gesture = MoveGesture::press(&style, Point::new(p[0], p[1]), mods, Directions::Eight);
    // Inside the selection: cut the selected pixels (⌥ copies them) and drag them as a floating piece.
    if pixels_now {
        let before = app.session.active().and_then(photocraft_engine::float_cmds::floating).cloned();
        if !crate::move_ui::float_selected_for_drag(app, mods.alt) {
            return (ToolAction::Done, None);
        }
        crate::move_ui::bind_floating_drag(app);
        crate::move_mods::begin(app, mods.alt, DragOf::Pixels);
        let mut run = Run::plain(Kind::Pixels, p);
        run.gesture = Some(gesture);
        run.box_rect = moving_box(app, true);
        run.floating_before = before;
        run.picked = picked;
        return (ToolAction::Claimed, Some(run));
    }
    // A native channel drag copies samples itself, so Alt must not duplicate the layer.
    let channel = crate::move_ui::begin_channel_drag(app, mods.alt);
    let of = if channel {
        DragOf::Pixels
    } else if outside {
        DragOf::LayersAndSelection
    } else {
        DragOf::Layers
    };
    crate::move_mods::begin(app, mods.alt, of);
    let mut run = Run::plain(Kind::Layers, p);
    run.moves_selection = channel && app.session.active().is_some_and(|st| st.doc.selection.is_some());
    run.gesture = Some(gesture);
    run.box_rect = moving_box(app, false);
    run.shown_rect = app.session.active().and_then(|st| layers_box(st, crate::snap_ui::tree_rect));
    run.type_guides = moving_type_guides(app);
    run.picked = picked;
    run.unsnapped = app.session.active().is_some_and(|st| {
        photocraft_engine::layer_multi_cmds::move_targets(&st.doc, st.selected_layers()).iter().any(|id| crate::move_lock::background_moves_freely(st, *id))
    });
    (ToolAction::Claimed, Some(run))
}

/// The document's only layer when it is the Background and the Move tool pressed it at `p`: its drag can copy it to
/// another document (#27054). With Auto-Select off it must be selected, as any layer the tool moves; with it on, a click
/// or an earlier marquee may have deselected it.
fn lone_background(app: &PhotocraftApp, p: [f64; 2], mods: Mods) -> Option<(photocraft_doc::DocId, photocraft_doc::LayerId)> {
    let st = app.session.active()?;
    let [layer] = st.doc.layers.as_slice() else { return None };
    (app.ui.tool == Tool::Move
        && !mods.cmd
        && !mods.alt
        && st.doc.is_background(layer.id)
        && (app.ui.tool_options.move_auto_select || st.selected_layers() == [layer.id])
        && st.doc.selection.is_none()
        && st.doc.quick_mask.is_none()
        && st.channel_view.target == photocraft_engine::channel_cmds::ChannelTarget::Composite
        && inside_document(app, p))
    .then_some((st.doc.id, layer.id))
}

/// How far apart two coordinates may be and still line up exactly: the moved box sits on whole pixels.
const EXACT: f64 = 1e-6;

/// With View › Snap off and Smart Guides on, the smart guides of the edges and centres of `moved` (the box at the
/// offset the drag commits) that line up exactly with another layer's, as in the reference application: nothing
/// pulls, the line only marks the coincidence (#16857). Snap on draws its lines through `snap_rect`; Smart Guides off
/// or the suspend key held draws none.
fn exact_lines(app: &PhotocraftApp, cx: &mut ToolContext<'_>, moved: kurbo::Rect, start: [f64; 4], mods: Mods, moving_pixels: bool) {
    let Some(idx) = app.session.active_index() else { return };
    let options = crate::canvas::snap_ui::options(app, app.session.documents().get(idx).map(|st| st.doc.id));
    if options.on || !options.smart_guides || craft::ui::canvas::snap_suspended(mods, craft::keymap::Platform::current(), options.suspend, false) {
        return;
    }
    let targets = crate::canvas::snap_ui::move_snap_targets(app, idx, options, moving_pixels, Some(start));
    let (_, lines) = targets.snap_rect_of(moved, EXACT, SnapKinds::ALL);
    cx.add_snapped(lines);
}

/// With Smart Guides on, the equal gaps `moved` (the box at the offset the drag commits) makes with the layers beside it
/// in a row or a column, as the reference application marks them: an arrow across each gap with its length in the ruler
/// unit beside it (#16854, #19830). At 100 % a single layer's gaps are marked whether or not anything pulls: also with
/// Snap or Snap To › Layers off, or the suspend key held (#28342). There a group, several layers, a mask moved alone and
/// other zoom levels are not measured and mark none. A dragged point-type layer has no box here ([`follow`]) and marks
/// none in any state. `start` is the box the drag started from, `zoom` the zoom of the canvas the drag runs on (see
/// [`start_lines`]).
fn equal_gaps(app: &PhotocraftApp, units: &Units, moved: kurbo::Rect, start: [f64; 4], mods: Mods, zoom: f32) -> Vec<Measure> {
    let Some(idx) = app.session.active_index() else { return Vec::new() };
    let options = crate::canvas::snap_ui::options(app, app.session.documents().get(idx).map(|st| st.doc.id));
    let Some(st) = app.session.documents().get(idx) else { return Vec::new() };
    let suspended = craft::ui::canvas::snap_suspended(mods, craft::keymap::Platform::current(), options.suspend, false);
    let snapping = options.on && options.layers && !suspended;
    if !options.smart_guides || !(snapping || (zoom == 1.0 && drags_one_layer(app, st))) {
        return Vec::new();
    }
    let (dpi, size) = (f64::from(st.doc.resolution_dpi), st.doc.size);
    let ur = &app.session.prefs().units_and_rulers;
    let targets = crate::canvas::snap_ui::move_snap_targets(app, idx, options, false, Some(start));
    let label = |gap: &EqualGap| {
        let extent = f64::from(if gap.along == Axis::Y { size.height } else { size.width });
        crate::prefs::ruler_length(units, ur, gap.len(), dpi, extent)
    };
    targets.equal_gaps(moved).iter().map(|gap| Measure::gap(gap).labelled(label(gap))).collect()
}

/// Whether a drag of the selected layers moves one whole layer that is not a group, not its targeted unlinked mask alone.
fn drags_one_layer(app: &PhotocraftApp, st: &photocraft_engine::DocState) -> bool {
    use photocraft_engine::layer_multi_cmds::{MoveAim, split_move};
    let aim = if app.vector_mask_targeted() { MoveAim::VectorMask } else { MoveAim::from(app.layer_mask_targeted()) };
    let (masks, moved) = split_move(&st.doc, st.selected_layers(), aim);
    masks.is_empty() && matches!(moved.as_slice(), [only] if st.doc.layer(*only).is_some_and(|l| !l.is_group()))
}

/// The lines a locked drag keeps on the canvas while its alert is open (#19855): those the box at the offset it reached
/// lines up with exactly, under the drag's Snap, Smart Guides and suspend-key rules, with the [`start_lines`] the drag
/// showed for its start box `start`; `zoom` is the zoom of the canvas the drag runs on (see [`start_lines`]).
fn held_lines(app: &PhotocraftApp, moved: kurbo::Rect, start: [f64; 4], mods: Mods, zoom: f32) -> Vec<SnapLine> {
    let Some(idx) = app.session.active_index() else { return Vec::new() };
    let options = snap_ui::options(app, app.session.documents().get(idx).map(|st| st.doc.id));
    if !(options.on || options.smart_guides) || craft::ui::canvas::snap_suspended(mods, craft::keymap::Platform::current(), options.suspend, false) {
        return Vec::new();
    }
    let mut lines = snap_ui::move_snap_targets(app, idx, options, false, Some(start)).snap_rect_of(moved, EXACT, SnapKinds::ALL).1;
    // The lines above are those of `moved` itself, so no rounding parts them from the start's.
    lines.extend(start_lines(app, moved, start, mods, zoom, OtherLines::RoundedBy(kurbo::Vec2::ZERO)));
    lines
}

/// The other guides a drag draws, beside which [`start_lines`] draws the start's.
enum OtherLines<'a> {
    /// These lines only: point type draws just some of those its box lines up with.
    Drawn(&'a [SnapLine]),
    /// Every guide the moved box lines up with, except that with Snap on none is drawn across an axis on which rounding to
    /// whole pixels took the box this far from the one the canvas snap drew its lines for (zoomed in, the moved box can
    /// land on a target the pointer is out of reach of).
    RoundedBy(kurbo::Vec2),
}

/// With Smart Guides on, View › Snap on or off, the smart guides of `moved` (the box at the offset the drag commits) on
/// the box `start` the drag started from, or for groups and several layers on the boxes their layers started from (#28346).
/// These lines only mark an exact match (#28344), so a layer's start holds it against no other target (#27204); with
/// Snap on a group is pulled to its layers' starts by the snap targets. Where another smart guide is drawn at the same place, its line stands alone; a canvas edge or grid line
/// there is not painted, so the start's line stays. `zoom` is the zoom of the canvas the drag runs on (not the main
/// view's), in the unit of [`PhotocraftApp::current_zoom`]: 1 is 100 %. `other` tells which other guides the drag draws.
fn start_lines(app: &PhotocraftApp, moved: kurbo::Rect, start: [f64; 4], mods: Mods, zoom: f32, other: OtherLines<'_>) -> Vec<SnapLine> {
    let Some(idx) = app.session.active_index() else { return Vec::new() };
    let options = snap_ui::options(app, app.session.documents().get(idx).map(|st| st.doc.id));
    let suspended = craft::ui::canvas::snap_suspended(mods, craft::keymap::Platform::current(), options.suspend, false);
    if !options.layers || !options.smart_guides || suspended {
        return Vec::new();
    }
    let Some(marks) = snap_ui::start_marks(app, start, options.on, zoom) else { return Vec::new() };
    let mut lines = marks.targets.snap_rect_of(moved, EXACT, SnapKinds::ALL).1;
    if !lines.is_empty() {
        let (others, rounded) = match other {
            OtherLines::Drawn(lines) => (lines.to_vec(), kurbo::Vec2::ZERO),
            OtherLines::RoundedBy(rounded) => {
                (snap_ui::move_snap_targets(app, idx, options, false, Some(start)).snap_rect_of(moved, EXACT, SnapKinds::ALL).1, rounded)
            }
        };
        // With Snap off `exact_lines` draws the others at `moved` itself.
        let drawn = |along: Axis| !options.on || if along == Axis::Y { rounded.x.abs() < EXACT } else { rounded.y.abs() < EXACT };
        // The points other artboards repeat the start at belong to it: its line runs on from the start to them (#28347).
        let points = snap_ui::board_points(app, start);
        let at_point = |line: &SnapLine| points.iter().any(|p| (if line.along == Axis::X { p.y } else { p.x } - line.position).abs() < EXACT);
        lines.retain(|line| {
            at_point(line)
                || !(drawn(line.along) && others.iter().any(|o| o.kind.is_smart() && o.along == line.along && (o.position - line.position).abs() < EXACT))
        });
    }
    if !marks.own_box {
        // Each line reaches to the box of the layer it lines up with, not to the union `start`.
        return lines;
    }
    let start = kurbo::Rect::new(start[0], start[1], start[2], start[3]);
    lines.into_iter().map(|line| between_boxes(line, moved, start)).collect()
}

/// `line`, a guide between the dragged box `moved` and the box `start` it came from, with its measured length: a box that
/// meets the line with its centre holds that end at its centre, one that meets it with an edge at its far side (#28345,
/// #17238). Where the box met with an edge reaches past that centre, its far side is the one its middle lies towards.
/// Level along the line, neither side is the far one and the edge keeps both; two centres that are one point, as back at
/// the start, leave the line its length.
fn between_boxes(mut line: SnapLine, moved: kurbo::Rect, start: kurbo::Rect) -> SnapLine {
    let ends = |r: kurbo::Rect| {
        let (across, along, sides) =
            if line.along == Axis::X { (r.center().y, r.center().x, (r.x0, r.x1)) } else { (r.center().x, r.center().y, (r.y0, r.y1)) };
        if (across - line.position).abs() < EXACT { (along, along) } else { sides }
    };
    let (a, b) = (ends(moved), ends(start));
    let (mut from, mut to) = (a.0.min(b.0), a.1.max(b.1));
    // A centre, whose two ends are one, ends the line even where the other box reaches past it.
    for ((at, end), (low, high)) in [(a, b), (b, a)] {
        let side = low.midpoint(high) - at;
        if at == end && side > EXACT {
            from = at;
        } else if at == end && side < -EXACT {
            to = at;
        }
    }
    if to - from > EXACT {
        line.span = Some((from, to));
    }
    line
}

/// The way a snap target runs, and the part of an offset that moves a box across it.
type AcrossAxis = (Axis, fn(kurbo::Vec2) -> f64);

/// Each axis takes its nearest alignment from the glyph edges, the old layer center, or the baseline origin.
/// The same target set, view-scaled reach and suspend key as the ordinary Move drag apply. Returns the pull and the
/// lines it drew, for the caller to hand to the host.
fn snap_moving_type(
    app: &PhotocraftApp,
    view: &CanvasView,
    guides: &PointTypeGuides,
    box_rect: Option<[f64; 4]>,
    delta: kurbo::Vec2,
    mods: Mods,
) -> (kurbo::Vec2, Vec<SnapLine>) {
    let none = (kurbo::Vec2::ZERO, Vec::new());
    let Some(idx) = app.session.active_index() else { return none };
    let options = snap_ui::options(app, app.session.documents().get(idx).map(|st| st.doc.id));
    if !(options.on || options.smart_guides) {
        return none;
    }
    let Some(reach) = craft::ui::canvas::snap_tolerance(view, mods, craft::keymap::Platform::current(), options.suspend, false) else {
        return none;
    };
    let (delta, reach) = if options.on { (delta, reach) } else { (kurbo::Vec2::new(delta.x.round(), delta.y.round()), EXACT) };
    let targets = snap_ui::move_snap_targets(app, idx, options, false, None);
    let [x0, y0, x1, y1] = guides.glyphs;
    let edges = targets.snap_rect_edges_of(kurbo::Rect::new(x0, y0, x1, y1) + delta, reach, SnapKinds::ALL, &[Axis::Y, Axis::X]);
    let center = box_rect.map(|[x0, y0, x1, y1]| {
        let rect = kurbo::Rect::new(x0, y0, x1, y1) + delta;
        let center = rect.center();
        let mut offset = kurbo::Vec2::ZERO;
        let mut lines = Vec::new();
        for (along, at, extent, component) in [(Axis::Y, center.x, (rect.y0, rect.y1), &mut offset.x), (Axis::X, center.y, (rect.x0, rect.x1), &mut offset.y)] {
            if let Some(mut target) = targets.nearest_within(along, at, Some(extent), reach, SnapKinds::ALL) {
                *component = target.position - at;
                // The SDK constructs guide lines. Keep the selected target and extend its line across the old box.
                // The box met it where it pulls; its centre may lie beyond that, so the limit goes for the line.
                target.pull_extent = None;
                let mut selected = SnapTargets::new().reach_past_spans();
                selected.add(target);
                let point = if along == Axis::Y { Point::new(target.position, center.y) } else { Point::new(center.x, target.position) };
                let (_, mut guide_lines) = selected.snap_point(point, 0.0);
                if let Some(mut line) = guide_lines.pop() {
                    line.span = target.span.map(|(lo, hi)| (lo.min(extent.0), hi.max(extent.1)));
                    lines.push(line);
                }
            }
        }
        (offset, lines)
    });
    let [x, y] = guides.origin;
    let origin = Point::new(x, y) + delta;
    let (snapped, origin_lines) = targets.snap_point(origin, reach);
    let origin_delta = snapped - origin;
    // An equal-gap pull of the glyphs (#19831) draws no snap line: the edges' offset counts on an axis where it lands
    // them on equal gaps.
    let glyphs = kurbo::Rect::new(x0, y0, x1, y1) + delta;
    let gaps = targets.equal_gaps(glyphs + edges.0);
    let on_gap = |along: Axis, d: f64| d != 0.0 && gaps.iter().any(|g| g.along == across_axis(along));
    let candidates = [Some(edges), center, Some((origin_delta, origin_lines))];
    // What each candidate moves: a target pulls it only where this lies within the target's own length.
    let shapes = [Some(glyphs), box_rect.map(|[x0, y0, x1, y1]| kurbo::Rect::new(x0, y0, x1, y1) + delta), Some(kurbo::Rect::from_points(origin, origin))];
    let axes: [AcrossAxis; 2] = [(Axis::Y, |d| d.x), (Axis::X, |d| d.y)];
    // An axis's candidate, its correction and whether it is an equal gap alone; `gaps` false leaves those out.
    let pick = |(along, distance): AcrossAxis, gaps: bool, dropped: [bool; 3]| {
        let mut best: Option<(usize, f64, bool)> = None;
        for (i, (delta, lines)) in candidates.iter().enumerate().filter_map(|(i, c)| c.as_ref().map(|c| (i, c))) {
            let d = distance(*delta);
            let lined = lines.iter().any(|line| line.along == along);
            let gap_only = gaps && !lined && i == 0 && on_gap(along, d);
            // Keep edges before centers at ties, like the ordinary Move rectangle; an equal gap wins only when nearer.
            let better =
                |(_, old, old_gap_only): (usize, f64, bool)| d.abs() < old.abs() - 1e-9 || (old_gap_only && !gap_only && (d.abs() - old.abs()).abs() <= 1e-9);
            if (lined || gap_only) && dropped.get(i) == Some(&false) && best.is_none_or(better) {
                best = Some((i, d, gap_only));
            }
        }
        best
    };
    // The lines of candidate `i` along an axis whose target still pulls it where `offset` lands it.
    let held = |along: Axis, i: usize, offset: kurbo::Vec2| -> Vec<SnapLine> {
        let (Some(Some((_, lines))), Some(Some(shape))) = (candidates.get(i), shapes.get(i)) else { return Vec::new() };
        let landed = *shape + offset;
        let extent = if along == Axis::Y { (landed.y0, landed.y1) } else { (landed.x0, landed.x1) };
        let pulls = |line: &&SnapLine| line.along == along && targets.nearest_at(along, line.position, extent, EXACT, SnapKinds::ALL).is_some();
        lines.iter().filter(pulls).copied().collect()
    };
    // A correction counts only where the type lands with both: the other axis's can bring a nearer neighbour into an
    // equal gap, or move the type past the end of a guide (#27081). One that no longer holds takes the axis's next
    // candidate, or none: gaps first, then the farther of the others, as its going can bring the other back. Every pass
    // but the last leaves out a gap, at most one per axis, or a candidate, so this ends.
    let mut drawn = Vec::new();
    let mut gaps_pull = [true; 2];
    let mut dropped = [[false; 3]; 2];
    let offset = loop {
        let picks = [pick(axes[0], gaps_pull[0], dropped[0]), pick(axes[1], gaps_pull[1], dropped[1])];
        let [x, y] = picks.map(|p| p.map_or(0.0, |(_, d, _)| d));
        let offset = kurbo::Vec2::new(x, y);
        let mut gap_lost = false;
        if picks.iter().flatten().any(|&(_, _, gap_only)| gap_only) {
            let landed = targets.equal_gaps(glyphs + offset);
            for ((picked, (along, _)), pull) in picks.iter().zip(axes).zip(&mut gaps_pull) {
                if picked.is_some_and(|(_, _, gap_only)| gap_only) && !landed.iter().any(|g| g.along == across_axis(along)) {
                    (*pull, gap_lost) = (false, true);
                }
            }
        }
        if gap_lost {
            dropped = [[false; 3]; 2];
            continue;
        }
        let lost = (picks.iter().zip(axes).zip(&mut dropped))
            .filter_map(|((picked, (along, _)), out)| picked.map(|(i, d, gap_only)| (i, d, gap_only, along, out)))
            .filter(|&(i, _, gap_only, along, _)| !gap_only && held(along, i, offset).is_empty())
            .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()));
        if let Some((i, _, _, _, out)) = lost {
            if let Some(out) = out.get_mut(i) {
                *out = true;
            }
            continue;
        }
        // An equal gap alone draws no line.
        for (picked, (along, _)) in picks.iter().zip(axes) {
            if let Some((i, _, false)) = *picked {
                drawn.extend(held(along, i, offset));
            }
        }
        break offset;
    };
    (if options.on { offset } else { kurbo::Vec2::ZERO }, drawn)
}

/// Use the host's exact snap reach and modifiers with targets rebuilt after a deferred press.
fn snap_after_pick(app: &PhotocraftApp, cx: &mut ToolContext<'_>, snap: &Snap, moved: kurbo::Rect, start: [f64; 4], moving_pixels: bool) -> kurbo::Vec2 {
    let (Some(idx), Some(reach)) = (app.session.active_index(), snap.reach(cx.mods, false)) else { return kurbo::Vec2::ZERO };
    let targets = crate::canvas::snap_ui::move_snap_targets(app, idx, snap.options(), moving_pixels, Some(start));
    let (offset, lines) = targets.snap_rect_of(moved, reach, SnapKinds::ALL);
    cx.add_snapped(lines);
    offset
}

/// The drag to `pointer`: the ⇧ lock, the snap of the moving box, the ⌥ duplicate and, while the button is down
/// (`readout`), the readout; the release applies its last sample without one.
/// A pass applies only its own pointer sample, so a second pass of a frame moves the offset to
/// the sample it is given and never re-applies an earlier one.
fn follow(run: &mut Run, app: &mut PhotocraftApp, pointer: &ToolPointer, cx: &mut ToolContext<'_>, readout: bool, pre_pick_snap: Option<&Snap>) -> bool {
    let Some(space) = cx.space() else { return true };
    let Some(gesture) = run.gesture.as_mut() else { return true };
    let zoom = space.view.zoom;
    // The zoom of this canvas as the app shows it (1 is 100 %), as `current_zoom` does for the main view.
    let shown_zoom = (zoom * f64::from(space.pixels_per_point)) as f32;
    gesture.follow(space.view.to_doc(pointer.pos), pointer.mods, zoom);
    // Inside its press the move is still a click: nothing snaps or moves.
    if !gesture.left_press() {
        return true;
    }
    let mut delta = gesture.value().delta;
    let mut type_lines = Vec::new();
    if let Some(guides) = &run.type_guides {
        let (pull, drawn) = snap_moving_type(app, &space.view, guides, run.box_rect, delta, pointer.mods);
        delta += pull;
        cx.add_snapped(drawn.iter().copied());
        type_lines = drawn;
    } else if let Some(b) = run.box_rect.filter(|_| !run.unsnapped) {
        let moved = kurbo::Rect::new(b[0], b[1], b[2], b[3]) + delta;
        delta += match pre_pick_snap {
            Some(snap) => snap_after_pick(app, cx, snap, moved, b, run.moves_selection),
            None => cx.snap_rect(moved),
        };
    }
    if run.kind == Kind::Layers {
        // PLAN: assumed `move_mods::moved(app, screen_len)` (tools-w65) duplicates once past its threshold.
        if !crate::move_mods::moved(app, delta.hypot() * zoom) {
            run.kind = Kind::Refused;
            run.prompted = true;
            run.moved = false;
            app.move_preview = None;
            app.move_gpu_preview = None;
            crate::move_mods::abandon(app);
            return false;
        }
    }
    let whole = |v: f64| v.round().clamp(-1e7, 1e7) as i32;
    let (dx, dy) = (whole(delta.x), whole(delta.y));
    run.offset = (dx, dy);
    run.delta = [f64::from(dx), f64::from(dy)];
    run.moved = true;
    // Point type takes its other lines from `snap_moving_type`; it marks its start position as other layers do.
    if let Some(b) = run.box_rect.filter(|_| run.type_guides.is_some()) {
        let moved = kurbo::Rect::new(b[0], b[1], b[2], b[3]) + kurbo::Vec2::new(run.delta[0], run.delta[1]);
        cx.add_snapped(start_lines(app, moved, b, pointer.mods, shown_zoom, OtherLines::Drawn(&type_lines)));
    }
    if let Some(b) = run.box_rect.filter(|_| run.type_guides.is_none() && !run.unsnapped) {
        let moved = kurbo::Rect::new(b[0], b[1], b[2], b[3]) + kurbo::Vec2::new(run.delta[0], run.delta[1]);
        exact_lines(app, cx, moved, b, pointer.mods, run.moves_selection);
        if !run.moves_selection {
            let rounded = kurbo::Vec2::new(run.delta[0], run.delta[1]) - delta;
            cx.add_snapped(start_lines(app, moved, b, pointer.mods, shown_zoom, OtherLines::RoundedBy(rounded)));
        }
        // Measured for layers; a floating selection keeps today's lines alone. The host shows only the pass's last
        // move's marks and keeps them while the drag rests.
        match run.kind {
            Kind::Layers if !crate::move_ui::moves_isolated_samples(app) => {
                cx.add_measures(equal_gaps(app, &cx.units(), moved, b, pointer.mods, shown_zoom));
                // Outlined only while the other guides are: Snap on, and the suspend key not held.
                let options = snap_ui::options(app, app.session.active().map(|st| st.doc.id));
                let suspended = craft::ui::canvas::snap_suspended(pointer.mods, craft::keymap::Platform::current(), options.suspend, false);
                run.boards = if options.on && !suspended { snap_ui::lined_up_boards(app, run.delta) } else { Vec::new() };
            }
            Kind::Layers => run.boards.clear(),
            Kind::LockedDrag => run.lines = held_lines(app, moved, b, pointer.mods, shown_zoom),
            _ => {}
        }
    }
    if readout && let Some(st) = app.session.active() {
        let x_arrow = if dx < 0 { "←" } else { "→" };
        let y_arrow = if dy < 0 { "↑" } else { "↓" };
        let (dpi, size) = (f64::from(st.doc.resolution_dpi), st.doc.size);
        let prefs = &app.session.prefs().units_and_rulers;
        let (unit, units) = (prefs.rulers, cx.units());
        // In the ruler unit, percent of the canvas along each axis (#28921).
        let distance = |px: i32, extent: u32| {
            let value = unit.from_px(f64::from(px.unsigned_abs()), dpi, f64::from(extent), prefs.point_size.per_inch());
            units.text(crate::prefs::unit_kind(unit), value, 0..=unit.decimals())
        };
        cx.readout(vec![(Label::from(x_arrow), distance(dx, size.width)), (Label::from(y_arrow), distance(dy, size.height))]);
    }
    true
}

/// Space moves the layer marquee instead of sizing it. With Shift or Alt it keeps sizing: what the reference
/// application does there is not measured (#28545).
fn repositions(pointer: &ToolPointer, cx: &ToolContext<'_>) -> bool {
    cx.held(Key::Space) && !pointer.mods.shift && !pointer.mods.alt
}

impl CanvasTool for MoveRun<'_> {
    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        let Some(space) = cx.space() else { return ToolAction::Ignored };
        let at = space.view.to_doc(pointer.pos);
        if self.drag_only {
            self.state.pending_drag = Some(PendingDrag { at: [at.x, at.y], mods: pointer.mods, resets_rotation: true });
            return ToolAction::Claimed;
        }
        // A new press of its own ends any press handed over earlier.
        self.state.pending_drag = None;
        let style = ConstrainStyle::new(f64::from(cx.slop), f64::from(cx.slop));
        // A double-click on type edits it, as in Photoshop (#1132): only the selected Move tool, not a ⌘ stand-in for
        // another tool, and not while a transform box is open (its double-click commits).
        if pointer.clicks >= 2 {
            let edited = self.scope.with_app(|app| {
                if app.ui.tool != Tool::Move || app.ui.transform.is_some() {
                    return false;
                }
                let ctx = app.ctx().clone();
                crate::type_tool::edit_at(app, &ctx, at.x, at.y)
            });
            if edited {
                self.state.run = None;
                return ToolAction::Done;
            }
        }
        let zoom = pressed_zoom(cx);
        let (action, run) = self.scope.with_app(|app| {
            // Asked before the press: Auto-Select's marquee clears the layer selection.
            let background = lone_background(app, [at.x, at.y], pointer.mods);
            let (action, mut run) = press_at(app, &space.view, [at.x, at.y], zoom, pointer.mods, style);
            // Only from the modes the copy takes: a Duotone drag stays one the lock refuses, at the first move.
            let background = background.filter(|_| app.session.active().is_some_and(|st| photocraft_engine::layer_copy_cmds::layered(st.doc.mode)));
            if let Some(run) = run.as_mut().filter(|_| background.is_some()) {
                run.background = background;
                // An alert at the first move would end the drag before it reaches the other document.
                if run.kind == Kind::Refused {
                    run.kind = Kind::LockedDrag;
                }
            }
            (action, run)
        });
        self.state.run = run;
        action
    }

    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        // A handed-over press starts the Move tool's own press once the pointer has left it. Until then it is still a
        // click, which adds no step and keeps floating pixels, however many moves the pass brings.
        let still_on_press = self.state.pending_drag.as_ref().is_some_and(|pending| {
            !pending.resets_rotation
                && !cx.space().is_some_and(|space| {
                    let at = space.view.to_doc(pointer.pos);
                    leaves_press(pending.at, [at.x, at.y], pointer.mods, space.view.zoom, f64::from(cx.slop))
                })
        });
        if still_on_press {
            return;
        }
        let Some(space) = cx.space() else { return };
        if let Some(PendingDrag { at, mods, .. }) = self.state.pending_drag.take() {
            let style = ConstrainStyle::new(f64::from(cx.slop), f64::from(cx.slop));
            let zoom = pressed_zoom(cx);
            let (_, run) = self.scope.with_app(|app| press_at(app, &space.view, at, zoom, mods, style));
            self.state.run = run;
            self.refresh_snap = true;
        }
        let pre_pick_snap = self.pass_snap.filter(|_| self.refresh_snap);
        let Some(run) = self.state.run.as_mut() else { return };
        let at = space.view.to_doc(pointer.pos);
        match run.kind {
            Kind::Marquee => {
                let reposition = repositions(pointer, cx);
                self.scope.with_app(|app| {
                    crate::move_box::drag_to(app, [at.x, at.y], reposition);
                    crate::move_box::readout(app, cx);
                });
            }
            Kind::Refused => {
                if !std::mem::replace(&mut run.prompted, true) {
                    let whole = run.whole_layers;
                    self.scope.with_app(|app| if whole { crate::move_lock::prompt_whole_layers(app) } else { crate::move_lock::prompt(app) });
                }
            }
            Kind::LockedDrag if run.gesture.is_none() => run.moved = true,
            Kind::Layers | Kind::Pixels | Kind::LockedDrag | Kind::Background(_) => {
                if !self.scope.with_app(|app| follow(run, app, pointer, cx, true, pre_pick_snap)) {
                    self.state.run = None;
                }
            }
        }
    }

    fn release(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        // A handed-over press released away from where it was pressed may have moved in the pass that handed it over
        // (the other tool took that move): it is a drag from the press to here, which the run below ends. `drag` leaves
        // a press the pointer has not left pending, and that one is a click.
        if self.state.pending_drag.as_ref().is_some_and(|pending| !pending.resets_rotation) {
            self.drag(pointer, cx);
        }
        if let Some(pending) = self.state.pending_drag.take() {
            // Rotate View's double-click still resets the view; a press another tool handed over does not.
            if pending.resets_rotation
                && pointer.clicks >= 2
                && let Some(space) = cx.space()
            {
                let mut view = space.view;
                view.rotation = 0.0;
                cx.set_view(view);
            }
            if !pending.resets_rotation {
                self.scope.with_app(|app| click_handed_over(app, pending.at, pending.mods));
            }
            return;
        }
        let Some(mut run) = self.state.run.take() else { return };
        let pre_pick_snap = self.pass_snap.filter(|_| self.refresh_snap);
        let Some(space) = cx.space() else {
            self.scope.with_app(crate::move_ui::cancel_channel_drag);
            return;
        };
        let at = space.view.to_doc(pointer.pos);
        if run.kind == Kind::LockedDrag {
            // The layer stays and no history step is added: the drag ends with the message, its guides kept until the
            // alert closes.
            // A lone Background converted to an ordinary layer since the press is no longer locked.
            let unlocked = run
                .background
                .is_some_and(|(doc, layer)| !self.scope.with_app(|app| app.session.documents().iter().any(|d| d.doc.id == doc && d.doc.is_background(layer))));
            if run.moved && !unlocked {
                let whole = run.whole_layers;
                let id = self.scope.with_app(|app| if whole { crate::move_lock::prompt_whole_layers(app) } else { crate::move_lock::prompt(app) });
                cx.add_snapped(run.lines.iter().copied());
                let canvas = self.scope.with_app(|app| canvas_of(app, self.host));
                self.state.held = canvas.filter(|_| !run.lines.is_empty()).map(|canvas| (canvas, id, std::mem::take(&mut run.lines)));
            }
            return;
        }
        self.scope.with_app(|app| match run.kind {
            Kind::Marquee => {
                crate::move_box::release(app, [at.x, at.y], repositions(pointer, cx));
            }
            Kind::Refused | Kind::LockedDrag => {}
            Kind::Background(target) => {
                follow(&mut run, app, pointer, cx, false, pre_pick_snap);
                if run.moved && crate::move_lock::background_target(app) == Some(target) {
                    crate::dialogs::move_background_prompt::open(app, target);
                }
            }
            Kind::Layers | Kind::Pixels => {
                if run.kind == Kind::Pixels && crate::move_ui::discard_stale_float_drag(app) {
                    crate::move_mods::abandon(app);
                    return;
                }
                // A click (released without leaving its press) never moves: `follow` snaps nothing inside the press.
                if !follow(&mut run, app, pointer, cx, false, pre_pick_snap) {
                    return;
                }
                // Asked before the move is recorded, after `follow` made any ⌥ copy still to come.
                let copy_on_top = crate::move_mods::copy_on_top(app);
                let (dx, dy) = run.offset;
                if run.kind == Kind::Layers {
                    if run.moved {
                        crate::move_ui::finish(app, f64::from(dx), f64::from(dy));
                    } else {
                        // A click: its render, still running, is kept for a drag that follows.
                        crate::move_ui::discard_preview(app);
                        crate::move_ui::cancel_channel_drag(app);
                    }
                } else if !run.moved {
                    // The piece never moved: Undo isn't spent putting it back.
                    let _ = app.run("select.drop", json!({}));
                } else if (dx, dy) != (0, 0)
                    && let Err(e) = app.run("select.float", json!({"dx": dx, "dy": dy}))
                {
                    app.ui.status = e;
                    app.ui.status_error = true;
                }
                if run.kind == Kind::Pixels {
                    // The floating piece shows from the document now, also when the drag snapped back to where it
                    // began: the drag's preview is spent.
                    app.move_preview = None;
                }
                crate::move_mods::finish(app, copy_on_top);
            }
        });
    }

    fn each_pass(&mut self, cx: &mut ToolContext<'_>) {
        // Another canvas's pass neither shows nor drops them.
        let here = self.scope.with_app(|app| canvas_of(app, self.host));
        let Some((_, id, lines)) = self.state.held.as_ref().filter(|(canvas, ..)| Some(*canvas) == here) else { return };
        if self.scope.with_app(|app| crate::move_lock::open(app, *id)) {
            cx.add_snapped(lines.iter().copied());
        } else {
            self.state.held = None;
        }
    }

    fn cancel(&mut self, _reason: CancelReason, _cx: &mut ToolContext<'_>) {
        self.state.run = None;
        self.state.pending_drag = None;
        self.state.held = None;
        self.scope.with_app(|app| {
            crate::move_box::cancel(app);
            crate::move_mods::abandon(app);
            crate::move_ui::cancel_channel_drag(app);
        });
    }

    fn claims(&self) -> ToolClaims {
        if self.state.run.is_none() && self.scope.with_app(|app| floating(app)) { ToolClaims::NONE.keys(DROP_KEYS) } else { ToolClaims::NONE }
    }

    fn key(&mut self, key: &ToolKey, _cx: &mut ToolContext<'_>) -> bool {
        // The keys go to the ⌘ stand-in while it has the pointer, so ⌘-arrows nudge here, not in the preflight (#28294).
        if let ToolKey::Nudge { direction, mods, .. } = key {
            let time = self.scope.ctx().input(|i| i.time);
            return self.state.run.is_none()
                && self.scope.with_app(|app| {
                    app.ui.tool != Tool::Move
                        && mods.cmd
                        && crate::hold_keys::cmd_nudges(app)
                        && crate::move_mods::arrow_key(app, *direction, *mods, time, false)
                });
        }
        let enter = match key {
            ToolKey::Submit => true,
            ToolKey::Kept(chord) => *chord == DROP_KEYS[0],
            _ => false,
        };
        enter
            && self.state.run.is_none()
            && self.scope.with_app(|app| {
                if !floating(app) {
                    return false;
                }
                if let Err(e) = app.run("select.drop", json!({})) {
                    app.ui.status = e;
                    app.ui.status_error = true;
                }
                true
            })
    }

    fn paint(&self, draw: &Draw<'_>, cx: &ToolContext<'_>) {
        let Some(run) = self.state.run.as_ref().filter(|r| r.moved && matches!(r.kind, Kind::Layers | Kind::Pixels)) else { return };
        // The boards a dragged board lines up with, and the dragged board, outlined in the Smart Guides colour (#25459).
        if let (Some(space), Some(color)) = (cx.space(), self.scope.with_app(|app| snap_ui::smart_guide_color(app))) {
            for b in &run.boards {
                let r = egui::Rect::from_two_pos(space.view.to_screen(Point::new(b[0], b[1])), space.view.to_screen(Point::new(b[2], b[3])));
                draw.stroke(&PaintShape::Rect(r, egui::CornerRadius::ZERO), StrokeWidth::Medium, StrokeColor::Data(color));
            }
        }
        // The layers follow the pointer themselves, or their snapshot does; the arrow only when neither can.
        if self.scope.with_app(|app| crate::move_ui::showing(app) || crate::move_ui::snapshot_drag(app)) {
            return;
        }
        let Some(space) = cx.space() else { return };
        let Some(style) = cx.style() else { return };
        let from = space.view.to_screen(Point::new(run.start[0], run.start[1]));
        let to = space.view.to_screen(Point::new(run.start[0] + run.delta[0], run.start[1] + run.delta[1]));
        let travel = to - from;
        if travel.length() < 1.0 {
            return;
        }
        let dir = travel.normalized();
        let side = egui::vec2(-dir.y, dir.x);
        let accent = StrokeColor::Theme(style.color(style.tokens.color.overlay.line));
        draw.stroke(&PaintShape::Path(vec![from, to]), StrokeWidth::Medium, accent);
        draw.stroke(&PaintShape::Path(vec![to - dir * 10.0 + side * 5.0, to, to - dir * 10.0 - side * 5.0]), StrokeWidth::Medium, accent);
    }

    /// The arrow with the four-way cross below right of it, the hotspot on the arrow's tip (#16819), also inside the
    /// transform box; the plain arrow inside a selection, and ⌥'s copy arrow before a drag. A layer or pixels drag shows
    /// the small arrowhead, ⇧ and ⌥ alike: hollow for the layer that was already active or the selected pixels, solid
    /// for a layer Auto-Select picked at the press (#18160). The layer marquee keeps the hover cursor. With Auto-Select on,
    /// the plain arrow over an empty spot of an artboard, where a press moves nothing (#25451).
    fn cursor(&self, cx: &ToolContext<'_>) -> Cursor {
        if let Some(cursor) = self.scope.with_app(|app| crate::move_ui::native_selection_cursor(app, cx.mods, self.state.offset().is_some())) {
            return cursor;
        }
        let alt = cx.mods.alt;
        let at = cx.pointer.as_ref().zip(cx.space()).map(|(pointer, space)| space.view.to_doc(pointer.pos));
        match self.state.run.as_ref().map(|r| (r.kind, r.picked)) {
            Some((Kind::Layers | Kind::Pixels, picked)) => return Cursor::Painted(PaintedCursor::arrow(!picked)),
            Some((Kind::Refused | Kind::LockedDrag | Kind::Background(_), _)) => return Cursor::System(CursorIcon::Default),
            Some((Kind::Marquee, _)) | None => {}
        }
        self.scope.with_app(|app| {
            if crate::move_mods::copying(app, alt) {
                return Cursor::System(CursorIcon::Copy);
            }
            if at.is_some_and(|at| inside_selection(app, [at.x, at.y])) {
                return Cursor::System(CursorIcon::Default);
            }
            // Only idle Quick Mask entered without a selection was measured; preserve its other cursor cases.
            if !alt
                && app.session.active().is_some_and(|st| {
                    st.doc.quick_mask.is_some()
                        && st.doc.quick_mask_unselected
                        && st.doc.selection.is_none()
                        && !matches!(st.channel_view.target, photocraft_engine::channel_cmds::ChannelTarget::Alpha(_))
                })
            {
                return Cursor::System(CursorIcon::Default);
            }
            // ⌘ held in the Move tool itself, over the canvas: the solid arrowhead, no cross (#25465). Only that case
            // was measured; the pasteboard and the transform controls keep the cross.
            if cx.mods.cmd
                && app.ui.tool == Tool::Move
                && at.is_some_and(|at| inside_document(app, [at.x, at.y]))
                && crate::canvas::transform_controls_frame(app).is_none()
            {
                return Cursor::Painted(PaintedCursor::arrow(false));
            }
            // Measured with no modifier and without the transform controls. Inside a selection the arrow was returned
            // above; outside it a press on an empty spot picks nothing and draws a marquee.
            if cx.mods == Mods::NONE
                && app.ui.tool == Tool::Move
                && app.ui.tool_options.move_auto_select
                && self.state.run.is_none()
                && at.is_some_and(|at| on_empty_board(app, [at.x, at.y]))
                && crate::canvas::transform_controls_frame(app).is_none()
            {
                return Cursor::System(CursorIcon::Default);
            }
            Cursor::Painted(PaintedCursor::pointer_tool(PointerGlyph::Arrow, crate::icons::tool_icon(Tool::Move)))
        })
    }

    /// A layer or pixel move takes every move from the press, so a move of a few pixels moves; its click is decided by
    /// [`MoveGesture::left_press`] alone.
    fn takes_every_move(&self) -> bool {
        // A press another tool handed over (the Artboard tool's) is the Move tool's own press waiting for the pointer to
        // leave it, so it takes every move too; Rotate View's pending press keeps the host's drag threshold.
        let handed_over = self.state.pending_drag.as_ref().is_some_and(|pending| !pending.resets_rotation);
        handed_over
            || self.state.run.as_ref().is_some_and(|run| {
                matches!(run.kind, Kind::Layers | Kind::Pixels | Kind::Background(_)) || (run.kind == Kind::LockedDrag && run.gesture.is_some())
            })
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the Move Layer command")
    }
}

#[cfg(test)]
#[path = "move_artboard_label_tests.rs"]
mod move_artboard_label_tests;
#[cfg(test)]
#[path = "move_auto_select_with_selection_tests.rs"]
mod move_auto_select_with_selection_tests;
#[cfg(test)]
#[path = "move_board_outline_tests.rs"]
mod move_board_outline_tests;
#[cfg(test)]
#[path = "move_board_stand_in_tests.rs"]
mod move_board_stand_in_tests;
#[cfg(test)]
#[path = "move_ctrl_hover_cursor_tests.rs"]
mod move_ctrl_hover_cursor_tests;
#[cfg(test)]
#[path = "move_cursor_cross_tests.rs"]
mod move_cursor_cross_tests;
#[cfg(test)]
#[path = "move_drag_cursor_tests.rs"]
mod move_drag_cursor_tests;
#[cfg(test)]
#[path = "move_empty_selected_area_alert_tests.rs"]
mod move_empty_selected_area_alert_tests;
#[cfg(test)]
#[path = "../move_locked_drag_guides_tests.rs"]
mod move_locked_drag_guides_tests;
#[cfg(test)]
#[path = "move_quick_mask_cursor_tests.rs"]
mod move_quick_mask_cursor_tests;
#[cfg(test)]
#[path = "../smart_guides_equal_spacing_without_snapping_tests.rs"]
mod smart_guides_equal_spacing_without_snapping_tests;
#[cfg(test)]
#[path = "../snap_distance_tests.rs"]
mod snap_distance_tests;
#[cfg(test)]
#[path = "../snap_equal_spacing_run_tests.rs"]
mod snap_equal_spacing_run_tests;
#[cfg(test)]
#[path = "../snap_equal_spacing_tests.rs"]
mod snap_equal_spacing_tests;
#[cfg(test)]
#[path = "../snap_equal_spacing_vertical_tests.rs"]
mod snap_equal_spacing_vertical_tests;
#[cfg(test)]
#[path = "../snap_off_lines_tests.rs"]
mod snap_off_lines_tests;

#[cfg(test)]
mod type_guide_target_tests {
    use super::{PhotocraftApp, moving_type_guides};
    use serde_json::json;

    #[test]
    fn moving_point_type_only_uses_its_guides_when_the_type_moves() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 900, "height": 700, "resolution": 72})).unwrap();
        app.run("type.create", json!({"x": 400, "y": 300, "text": "Hxg", "font": "Inter", "size": 60})).unwrap();
        assert!(moving_type_guides(&app).is_some());

        app.run("layer.layerMask.revealAll", json!({})).unwrap();
        app.run("channel.target", json!({"channel": "mask"})).unwrap();
        assert!(moving_type_guides(&app).is_some());

        app.run("layer.layerMask.linked", json!({"linked": false})).unwrap();
        assert!(crate::move_ui::moves_isolated_samples(&app));
        assert!(moving_type_guides(&app).is_none());
    }
}
