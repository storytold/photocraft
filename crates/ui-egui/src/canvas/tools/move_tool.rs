//! The Move tool on the canvas host: a drag moves the selected layers, or the selected pixels
//! (they float until dropped), and a press on empty canvas with Auto-Select draws the layer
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
    /// The refusal message was shown.
    prompted: bool,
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
            prompted: false,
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
        self.run.as_ref().map(|run| run.kind == Kind::Pixels)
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

fn covers(sel: &photocraft_raster::Surface, p: [f64; 2]) -> bool {
    let mut v = [0.0f32];
    sel.read_pixel(p[0].floor() as i32, p[1].floor() as i32, &mut v);
    v[0] > 0.0
}

fn inside_selection(app: &PhotocraftApp, p: [f64; 2]) -> bool {
    app.session.active().and_then(|st| st.doc.selection.as_ref()).is_some_and(|sel| covers(sel, p))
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
        let b = match photocraft_engine::float_cmds::floating(st) {
            Some(f) => f.parts.outline().unwrap_or(sel).content_bounds().translate(f.offset.0, f.offset.1),
            None => sel.content_bounds(),
        };
        return (!b.is_empty()).then(|| rect4(b));
    }
    layers_box(st, crate::snap_ui::snapping_rect)
}

/// The union of what `rect` gives for each layer a drag moves.
fn layers_box(st: &photocraft_engine::DocState, rect: fn(&photocraft_doc::Document, photocraft_doc::LayerId) -> Option<[f64; 4]>) -> Option<[f64; 4]> {
    let movers = photocraft_engine::layer_multi_cmds::move_targets(&st.doc, st.selected_layers());
    photocraft_engine::snap::union(movers.into_iter().filter_map(|id| rect(&st.doc, id)))
}

fn moving_type_guides(app: &PhotocraftApp) -> Option<PointTypeGuides> {
    let st = app.session.active()?;
    let movers = photocraft_engine::layer_multi_cmds::move_targets(&st.doc, st.selected_layers());
    let [id] = movers.as_slice() else { return None };
    point_type_guides(&st.doc, st.doc.layer(*id)?)
}

/// Picks the layer under `p` as Auto-Select does, and says whether another layer became the active one.
fn pick_under(app: &mut PhotocraftApp, p: [f64; 2], mods: Mods, mode: &str, auto: bool) -> bool {
    let target = app.ui.tool_options.move_target.clone();
    let active_before = app.session.active().and_then(|st| st.active_layer);
    let revealed = crate::layer_reveal::mark(app);
    // After Show Previous / Next Layer Boundary a plain Auto-Select click picks the layer the outline shows (#18432).
    let plain_auto = app.ui.tool_options.move_auto_select && !mods.cmd && mode == "replace" && target == "layer";
    let _ = match plain_auto.then(|| crate::move_hover::cycled_layer(app, p)).flatten() {
        Some(layer) => app.run("layer.select", json!({"layer": layer.0, "mode": "replace"})),
        None => app.run("layer.pickAt", json!({"x": p[0], "y": p[1], "target": target, "mode": mode, "moveAutoSelect": auto})),
    };
    let picked = app.session.active().and_then(|st| st.active_layer) != active_before;
    note_move_pick(app, active_before);
    crate::layer_reveal::file(app, revealed);
    picked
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
        return snap_moving_type(app, view, &mut Vec::new(), guides, run.box_rect, delta, mods);
    }
    let (Some(idx), Some(b)) = (app.session.active_index(), run.box_rect.filter(|_| !run.unsnapped)) else { return kurbo::Vec2::ZERO };
    let options = snap_ui::options(app, app.session.documents().get(idx).map(|st| st.doc.id));
    let reach = craft::ui::canvas::snap_tolerance(view, mods, craft::keymap::Platform::current(), options.suspend, false).filter(|_| options.on);
    let Some(reach) = reach else { return kurbo::Vec2::ZERO };
    // The live drag of one layer also snaps to the box it started from.
    let start = (run.kind == Kind::Layers).then_some(b);
    let targets = snap_ui::move_snap_targets_from(app, idx, options, run.kind == Kind::Pixels, start);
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
    let (_, run) = press_at(app, press, mods, style);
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
            crate::move_box::drag_to(app, to);
            crate::move_box::release(app, to);
        }
        Kind::Refused => {
            crate::move_lock::prompt(app);
        }
        // A locked drag with no guides moves nothing and shows its message once the pointer has left the press.
        Kind::LockedDrag => {
            if left_press || run.gesture.is_none() {
                crate::move_lock::prompt(app);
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
            crate::move_mods::finish(app);
        }
    }
}

/// The press: Auto-Select's pick, the refusals, then the kind of drag it starts.
fn press_at(app: &mut PhotocraftApp, p: [f64; 2], mods: Mods, style: ConstrainStyle) -> (ToolAction, Option<Run>) {
    // The Cmd stand-in for a painting tool, or the Move tool itself.
    let standing_in = app.ui.tool != Tool::Move;
    // A selection tool's ⌘ press that moves the layer is refused on a locked layer before any pick or marquee
    // (production's `command_moves_layer` check in tool_input.rs `tool_event_with_view`). With the tools on which ⌘ is
    // the Move tool, the press picks the layer under the pointer first and the lock check below refuses only a move.
    if standing_in && super::family(app.ui.tool) == super::Family::Selection && crate::move_lock::blocked(app, true) {
        return (ToolAction::Claimed, Some(Run::plain(Kind::Refused, p)));
    }
    let marquee = |app: &mut PhotocraftApp, add: bool, auto: bool, clear: bool| {
        // PLAN: assumed `move_box::begin(app, p, add, move_auto_select, clear_on_empty)` as today.
        crate::move_box::begin(app, p, add, auto, clear);
        (ToolAction::Claimed, Some(Run::plain(Kind::Marquee, p)))
    };
    let pixels_now = crate::move_ui::moves_selected_pixels_with(app, Tool::Move);
    let mut picked = false;
    // A press that doesn't drag the floating piece drops it first.
    if !pixels_now && app.session.active().is_some_and(|st| photocraft_engine::float_cmds::floating(st).is_some()) {
        let _ = app.run("select.drop", json!({}));
    }
    // PLAN: `multiple_color_target` lives in `canvas/strokes.rs`; its owner may move it.
    if crate::canvas::strokes::multiple_color_target(app) {
        app.ui.status = "Move and transforms on several color channels are not implemented yet".into();
        return (ToolAction::Done, None);
    }
    // Auto-Select (or ⌘-click while it is off) picks the layer under the pointer first, not when
    // the selected pixels move. A stand-in keeps the ordinary point-pick behaviour, and takes
    // Auto-Select as it is set, as in Photoshop: the ⌘ that summons it doesn't turn it round too
    // (#9619). Only in the Move tool itself does ⌘ flip the option.
    let flip = mods.cmd && !standing_in;
    // The pick skips the locked Background, but a plain drag on the only Background still offers its conversion
    // through the lock route below, as with Auto-Select off (#24802).
    let converts = !standing_in && mods == Mods::NONE && crate::move_lock::background_target(app).is_some() && inside_document(app, p);
    if !pixels_now && !converts && app.ui.tool_options.move_auto_select != flip {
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
                    // Pressing locked selected pixels is a move-lock refusal; otherwise a
                    // locked-only hit can start a marquee (#4058).

                    if inside_selection(app, p) && crate::move_lock::blocked(app, standing_in) {
                        return (ToolAction::Claimed, Some(Run::plain(Kind::Refused, p)));
                    }
                    // Shift preserves the base selection for its additive marquee.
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
            picked = pick_under(app, p, mods, mode, auto);
            if locked_hit {
                return marquee(app, mods.shift, false, false);
            }
        }
    }
    // A locked layer: no drag, and the message once the pointer moves, or on release for the drag of one locked layer,
    // which still snaps and reads its offset where Smart Guides would show it (#19855).
    if crate::move_lock::blocked(app, standing_in) {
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
            return (ToolAction::Claimed, Some(Run::plain(Kind::Refused, p)));
        };
        let mut run = Run::plain(Kind::LockedDrag, p);
        if guides {
            run.gesture = Some(MoveGesture::press(&style, Point::new(p[0], p[1]), mods, Directions::Eight));
            run.box_rect = moving_box(app, false);
        }
        return (ToolAction::Claimed, Some(run));
    }
    // ⌥ copies the layers, which Indexed Color, Bitmap and Multichannel documents refuse: the drag must not move the
    // original instead (#27888).
    let copy_refused = mods.alt
        && !crate::move_ui::moves_selected_pixels_with(app, Tool::Move)
        && app.session.active().is_some_and(|st| !st.selected_layers().is_empty())
        && app.session.disabled_reason("layer.duplicate").is_some();
    if copy_refused {
        return (ToolAction::Claimed, Some(Run::plain(Kind::Refused, p)));
    }
    let gesture = MoveGesture::press(&style, Point::new(p[0], p[1]), mods, Directions::Eight);
    // With a selection: cut the selected pixels (⌥ copies them) and drag them as a floating piece,
    // from anywhere.
    if crate::move_ui::moves_selected_pixels_with(app, Tool::Move) {
        let before = app.session.active().and_then(photocraft_engine::float_cmds::floating).cloned();
        if !crate::move_ui::float_selected_for_drag(app, mods.alt) {
            return (ToolAction::Done, None);
        }
        crate::move_mods::begin(app, mods.alt);
        let mut run = Run::plain(Kind::Pixels, p);
        run.gesture = Some(gesture);
        run.box_rect = moving_box(app, true);
        run.floating_before = before;
        run.picked = picked;
        return (ToolAction::Claimed, Some(run));
    }
    // PLAN: assumed `move_mods::begin(app, alt)` (tools-w65) latches ⌥ for the duplicate.
    crate::move_mods::begin(app, mods.alt);
    let mut run = Run::plain(Kind::Layers, p);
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
fn exact_lines(app: &PhotocraftApp, cx: &mut ToolContext<'_>, moved: kurbo::Rect, mods: Mods, moving_pixels: bool) {
    let Some(idx) = app.session.active_index() else { return };
    let options = crate::canvas::snap_ui::options(app, app.session.documents().get(idx).map(|st| st.doc.id));
    if options.on || !options.smart_guides || craft::ui::canvas::snap_suspended(mods, craft::keymap::Platform::current(), options.suspend, false) {
        return;
    }
    let targets = crate::canvas::snap_ui::move_snap_targets(app, idx, options, moving_pixels);
    let (_, lines) = targets.snap_rect_of(moved, EXACT, SnapKinds::ALL);
    cx.add_snapped(lines);
}

/// With View › Snap and Smart Guides on, the equal gaps `moved` (the box at the offset the drag commits) makes with the
/// layers beside it in a row or a column, as the reference application marks them: an arrow across each gap with its
/// length in the ruler unit beside it (#16854, #19830). The suspend key held marks none; Snap off is not measured and marks
/// none either.
fn equal_gaps(app: &PhotocraftApp, units: &Units, moved: kurbo::Rect, mods: Mods) -> Vec<Measure> {
    let Some(idx) = app.session.active_index() else { return Vec::new() };
    let options = crate::canvas::snap_ui::options(app, app.session.documents().get(idx).map(|st| st.doc.id));
    if !options.on || !options.smart_guides || craft::ui::canvas::snap_suspended(mods, craft::keymap::Platform::current(), options.suspend, false) {
        return Vec::new();
    }
    let Some(st) = app.session.documents().get(idx) else { return Vec::new() };
    let (dpi, size) = (f64::from(st.doc.resolution_dpi), st.doc.size);
    let ur = &app.session.prefs().units_and_rulers;
    let targets = crate::canvas::snap_ui::move_snap_targets(app, idx, options, false);
    let label = |gap: &EqualGap| {
        let extent = f64::from(if gap.along == Axis::Y { size.height } else { size.width });
        crate::prefs::ruler_length(units, ur, gap.len(), dpi, extent)
    };
    targets.equal_gaps(moved).iter().map(|gap| Measure::gap(gap).labelled(label(gap))).collect()
}

/// The lines a locked drag keeps on the canvas while its alert is open (#19855): those the box at the offset it reached
/// lines up with exactly, under the drag's Snap, Smart Guides and suspend-key rules. With Snap on the drag's start box
/// `start` is a target, as in the canvas snap the drag used; with Snap off the targets are [`exact_lines`]'.
fn held_lines(app: &PhotocraftApp, moved: kurbo::Rect, start: [f64; 4], mods: Mods) -> Vec<SnapLine> {
    let Some(idx) = app.session.active_index() else { return Vec::new() };
    let options = snap_ui::options(app, app.session.documents().get(idx).map(|st| st.doc.id));
    if !(options.on || options.smart_guides) || craft::ui::canvas::snap_suspended(mods, craft::keymap::Platform::current(), options.suspend, false) {
        return Vec::new();
    }
    let start = options.on.then_some(start);
    snap_ui::move_snap_targets_from(app, idx, options, false, start).snap_rect_of(moved, EXACT, SnapKinds::ALL).1
}

/// Each axis takes its nearest alignment from the glyph edges, the old layer center, or the baseline origin.
/// The same target set, view-scaled reach and suspend key as the ordinary Move drag apply.
///
/// The guide lines it snaps to are added to `lines_out`, for the caller to hand to the host.
fn snap_moving_type(
    app: &PhotocraftApp,
    view: &CanvasView,
    lines_out: &mut Vec<SnapLine>,
    guides: &PointTypeGuides,
    box_rect: Option<[f64; 4]>,
    delta: kurbo::Vec2,
    mods: Mods,
) -> kurbo::Vec2 {
    let Some(idx) = app.session.active_index() else { return kurbo::Vec2::ZERO };
    let options = snap_ui::options(app, app.session.documents().get(idx).map(|st| st.doc.id));
    if !(options.on || options.smart_guides) {
        return kurbo::Vec2::ZERO;
    }
    let Some(reach) = craft::ui::canvas::snap_tolerance(view, mods, craft::keymap::Platform::current(), options.suspend, false) else {
        return kurbo::Vec2::ZERO;
    };
    let (delta, reach) = if options.on { (delta, reach) } else { (kurbo::Vec2::new(delta.x.round(), delta.y.round()), EXACT) };
    let targets = snap_ui::move_snap_targets(app, idx, options, false);
    let [x0, y0, x1, y1] = guides.glyphs;
    let edges = targets.snap_rect_edges_of(kurbo::Rect::new(x0, y0, x1, y1) + delta, reach, SnapKinds::ALL, &[Axis::Y, Axis::X]);
    let center = box_rect.map(|[x0, y0, x1, y1]| {
        let rect = kurbo::Rect::new(x0, y0, x1, y1) + delta;
        let center = rect.center();
        let mut offset = kurbo::Vec2::ZERO;
        let mut lines = Vec::new();
        for (along, at, extent, component) in [(Axis::Y, center.x, (rect.y0, rect.y1), &mut offset.x), (Axis::X, center.y, (rect.x0, rect.x1), &mut offset.y)] {
            if let Some(target) = targets.nearest_within(along, at, Some(extent), reach, SnapKinds::ALL) {
                *component = target.position - at;
                // The SDK constructs guide lines. Keep the selected target and extend its line across the old box.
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
    // Each axis's correction and whether it is an equal gap alone; `gaps` false leaves those out.
    let mut correction = |along, distance: fn(kurbo::Vec2) -> f64, gaps: bool| {
        let mut best: Option<(f64, &[SnapLine], bool)> = None;
        for (i, (delta, lines)) in candidates.iter().enumerate().filter_map(|(i, c)| c.as_ref().map(|c| (i, c))) {
            let d = distance(*delta);
            let lined = lines.iter().any(|line| line.along == along);
            let gap_only = gaps && !lined && i == 0 && on_gap(along, d);
            // Keep edges before centers at ties, like the ordinary Move rectangle; an equal gap wins only when nearer.
            let better = |(old, _, old_gap_only): (f64, &[SnapLine], bool)| {
                d.abs() < old.abs() - 1e-9 || (old_gap_only && !gap_only && (d.abs() - old.abs()).abs() <= 1e-9)
            };
            if (lined || gap_only) && best.is_none_or(better) {
                best = Some((d, lines, gap_only));
            }
        }
        let Some((d, lines, gap_only)) = best else { return (0.0, false) };
        // An equal gap alone draws no line.
        lines_out.extend(lines.iter().filter(|line| line.along == along).copied());
        (d, gap_only)
    };
    let (mut x, x_gap) = correction(Axis::Y, |d| d.x, true);
    let (mut y, y_gap) = correction(Axis::X, |d| d.y, true);
    // An equal gap counts only where the glyphs land with both corrections: the other axis's can bring a nearer
    // neighbour back. One that no longer holds takes the axis's nearest lined candidate, or none.
    if x_gap || y_gap {
        let landed = targets.equal_gaps(glyphs + kurbo::Vec2::new(x, y));
        let holds = |along: Axis| landed.iter().any(|g| g.along == across_axis(along));
        if x_gap && !holds(Axis::Y) {
            x = correction(Axis::Y, |d| d.x, false).0;
        }
        if y_gap && !holds(Axis::X) {
            y = correction(Axis::X, |d| d.y, false).0;
        }
    }
    let offset = kurbo::Vec2::new(x, y);
    if options.on { offset } else { kurbo::Vec2::ZERO }
}

/// Use the host's exact snap reach and modifiers with targets rebuilt after a deferred press.
fn snap_after_pick(app: &PhotocraftApp, cx: &mut ToolContext<'_>, snap: &Snap, moved: kurbo::Rect, moving_pixels: bool) -> kurbo::Vec2 {
    let (Some(idx), Some(reach)) = (app.session.active_index(), snap.reach(cx.mods, false)) else { return kurbo::Vec2::ZERO };
    let targets = crate::canvas::snap_ui::move_snap_targets(app, idx, snap.options(), moving_pixels);
    let (offset, lines) = targets.snap_rect_of(moved, reach, SnapKinds::ALL);
    cx.add_snapped(lines);
    offset
}

/// The drag to `pointer`: the ⇧ lock, the snap of the moving box, the ⌥ duplicate and, while the button is down
/// (`readout`), the readout; the release applies its last sample without one.
/// A pass applies only its own pointer sample, so a second pass of a frame moves the offset to
/// the sample it is given and never re-applies an earlier one.
fn follow(run: &mut Run, app: &mut PhotocraftApp, pointer: &ToolPointer, cx: &mut ToolContext<'_>, readout: bool, pre_pick_snap: Option<&Snap>) {
    let Some(space) = cx.space() else { return };
    let Some(gesture) = run.gesture.as_mut() else { return };
    let zoom = space.view.zoom;
    gesture.follow(space.view.to_doc(pointer.pos), pointer.mods, zoom);
    // Inside its press the move is still a click: nothing snaps or moves.
    if !gesture.left_press() {
        return;
    }
    let mut delta = gesture.value().delta;
    if let Some(guides) = &run.type_guides {
        let mut lines = Vec::new();
        delta += snap_moving_type(app, &space.view, &mut lines, guides, run.box_rect, delta, pointer.mods);
        cx.add_snapped(lines);
    } else if let Some(b) = run.box_rect.filter(|_| !run.unsnapped) {
        let moved = kurbo::Rect::new(b[0], b[1], b[2], b[3]) + delta;
        delta += match pre_pick_snap {
            Some(snap) => snap_after_pick(app, cx, snap, moved, run.kind == Kind::Pixels),
            None => cx.snap_rect(moved),
        };
    }
    if run.kind == Kind::Layers {
        // PLAN: assumed `move_mods::moved(app, screen_len)` (tools-w65) duplicates once past its threshold.
        crate::move_mods::moved(app, delta.hypot() * zoom);
    }
    let whole = |v: f64| v.round().clamp(-1e7, 1e7) as i32;
    let (dx, dy) = (whole(delta.x), whole(delta.y));
    run.offset = (dx, dy);
    run.delta = [f64::from(dx), f64::from(dy)];
    run.moved = true;
    if let Some(b) = run.box_rect.filter(|_| run.type_guides.is_none() && !run.unsnapped) {
        let moved = kurbo::Rect::new(b[0], b[1], b[2], b[3]) + kurbo::Vec2::new(run.delta[0], run.delta[1]);
        exact_lines(app, cx, moved, pointer.mods, run.kind == Kind::Pixels);
        // Measured for layers; a floating selection keeps today's lines alone. The host shows only the pass's last
        // move's marks and keeps them while the drag rests.
        if run.kind == Kind::Layers {
            cx.add_measures(equal_gaps(app, &cx.units(), moved, pointer.mods));
            // Outlined only while the other guides are: Snap on, and the suspend key not held.
            let options = snap_ui::options(app, app.session.active().map(|st| st.doc.id));
            let suspended = craft::ui::canvas::snap_suspended(pointer.mods, craft::keymap::Platform::current(), options.suspend, false);
            run.boards = if options.on && !suspended { snap_ui::lined_up_boards(app, run.delta) } else { Vec::new() };
        }
        if run.kind == Kind::LockedDrag {
            run.lines = held_lines(app, moved, b, pointer.mods);
        }
    }
    if readout {
        let x_arrow = if dx < 0 { "←" } else { "→" };
        let y_arrow = if dy < 0 { "↑" } else { "↓" };
        let Some(st) = app.session.active() else { return };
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
        let (action, run) = self.scope.with_app(|app| {
            // Asked before the press: Auto-Select's marquee clears the layer selection.
            let background = lone_background(app, [at.x, at.y], pointer.mods);
            let (action, mut run) = press_at(app, [at.x, at.y], pointer.mods, style);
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
        if let Some(PendingDrag { at, mods, .. }) = self.state.pending_drag.take() {
            let style = ConstrainStyle::new(f64::from(cx.slop), f64::from(cx.slop));
            let (_, run) = self.scope.with_app(|app| press_at(app, at, mods, style));
            self.state.run = run;
            self.refresh_snap = true;
        }
        let pre_pick_snap = self.pass_snap.filter(|_| self.refresh_snap);
        let Some(run) = self.state.run.as_mut() else { return };
        let Some(space) = cx.space() else { return };
        let at = space.view.to_doc(pointer.pos);
        match run.kind {
            Kind::Marquee => {
                self.scope.with_app(|app| {
                    crate::move_box::drag_to(app, [at.x, at.y]);
                    crate::move_box::readout(app, cx);
                });
            }
            Kind::Refused => {
                if !std::mem::replace(&mut run.prompted, true) {
                    self.scope.with_app(crate::move_lock::prompt);
                }
            }
            Kind::LockedDrag if run.gesture.is_none() => run.moved = true,
            Kind::Layers | Kind::Pixels | Kind::LockedDrag | Kind::Background(_) => {
                self.scope.with_app(|app| follow(run, app, pointer, cx, true, pre_pick_snap))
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
        let Some(space) = cx.space() else { return };
        let at = space.view.to_doc(pointer.pos);
        if run.kind == Kind::LockedDrag {
            // The layer stays and no history step is added: the drag ends with the message, its guides kept until the
            // alert closes.
            // A lone Background converted to an ordinary layer since the press is no longer locked.
            let unlocked = run
                .background
                .is_some_and(|(doc, layer)| !self.scope.with_app(|app| app.session.documents().iter().any(|d| d.doc.id == doc && d.doc.is_background(layer))));
            if run.moved && !unlocked {
                let id = self.scope.with_app(crate::move_lock::prompt);
                cx.add_snapped(run.lines.iter().copied());
                let canvas = self.scope.with_app(|app| canvas_of(app, self.host));
                self.state.held = canvas.filter(|_| !run.lines.is_empty()).map(|canvas| (canvas, id, std::mem::take(&mut run.lines)));
            }
            return;
        }
        self.scope.with_app(|app| match run.kind {
            Kind::Marquee => {
                crate::move_box::release(app, [at.x, at.y]);
            }
            Kind::Refused | Kind::LockedDrag => {}
            Kind::Background(target) => {
                follow(&mut run, app, pointer, cx, false, pre_pick_snap);
                if run.moved && crate::move_lock::background_target(app) == Some(target) {
                    crate::dialogs::move_background_prompt::open(app, target);
                }
            }
            Kind::Layers | Kind::Pixels => {
                // A click (released without leaving its press) never moves: `follow` snaps nothing inside the press.
                follow(&mut run, app, pointer, cx, false, pre_pick_snap);
                let (dx, dy) = run.offset;
                if run.kind == Kind::Layers {
                    if run.moved {
                        crate::move_ui::finish(app, f64::from(dx), f64::from(dy));
                    } else {
                        app.move_preview = None;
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
                crate::move_mods::finish(app);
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
            app.move_preview = None;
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
            // Measured with no modifier, without the transform controls and with no selected pixels a press would move.
            if cx.mods == Mods::NONE
                && app.ui.tool == Tool::Move
                && app.ui.tool_options.move_auto_select
                && self.state.run.is_none()
                && !crate::move_ui::moves_selected_pixels_with(app, Tool::Move)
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
#[path = "../move_locked_drag_guides_tests.rs"]
mod move_locked_drag_guides_tests;
#[cfg(test)]
#[path = "move_quick_mask_cursor_tests.rs"]
mod move_quick_mask_cursor_tests;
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
