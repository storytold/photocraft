//! The Vector family of the tool host: the Pen, Curvature Pen, Freeform Pen, the anchor tools, Direct Selection, Path
//! Selection and the Shape tools.
//!
//! [`tool`] builds the selected tool for one pass from the app's options; [`drain`] turns what the tools reported into
//! the draft in `app.ui.pen`, engine commands and dialogs after the run. A tool switch cancels the Pen through
//! `ToolHost::cancel`, which ends it with `PenEnd::Interrupted`; the next `drain` commits the draft.

use craft::behavior::geometry::{SnapKind, SnapKinds};
use craft::behavior::{CancelReason, CanvasView, Cursor, EditEvent, PartRef, PointerButton};
use craft::draw::geometry::ShapeGeometry;
use craft::draw::ui::pen::{AnchorTool, PenDraft, PenEvent, PenTool};
use craft::draw::ui::{EditSubpath, KnotRef, PathTool, PenEnd, PenMode, ShapeDragEvent, ShapeDragOptions, ShapeDragTool, ShapeKind};
use craft::keymap::Mods;
use craft::ui::canvas::{CanvasTool, ToolAccess, ToolAction, ToolClaims, ToolContext, ToolHost, ToolHostResponse, ToolKey, ToolPath, ToolPointer, ToolRegion};
use craft::ui::primitives::Draw;
use photocraft_doc::DocId;
use serde_json::json;

use super::freeform::{Admit, FreeformPenTool, freeform_locked_shape};
use super::path_ops::{PathSelectionEvent, PathSelectionPass, PathSelectionTool};
use super::pen::{self, pen_path};
use super::pen_resume::{current_doc, draft_before_finish, pen_resume_on_undo, remember_finish};
use super::{PenPath, PhotocraftApp, VectorOwner, cancel_stale_pen, capture_pen_owner};
use crate::canvas::document_display::CanvasHost;
use crate::canvas::tools::{FamilyTool, ToolScope};
use crate::direct_select::PathRef;
use crate::state::Tool;

/// The state of every vector tool, kept across passes in `CanvasTools::vector`.
pub(crate) struct VectorTools {
    /// The Pen and the Curvature Pen.
    pub(crate) pen: PenTool,
    /// The Shape tools.
    pub(crate) shapes: ShapeDragTool,
    /// The Freeform Pen.
    pub(crate) freeform: FreeformPenTool,
    /// Path Selection.
    pub(crate) path_selection: PathSelectionTool,
    /// The modifiers held at the last press, which can pick a Shape-tool drag's path operation (#13320).
    pub(crate) press_mods: Mods,
    /// The pane of the active document (its canvas `Ui`) where ⌘, held over a component with no button down, lends
    /// Path Selection to Direct Selection ([`Self::note_hover_lent`]).
    pub(crate) hover_lent: Option<egui::Id>,
    /// The keyboard focus Direct Selection's overlay is owed once it no longer lends Path Selection.
    pub(crate) lent_focus: Option<LentFocus>,
    /// The active shape layer whose anchors a path tool has drawn (`direct_select::undrawn_shape`). Kept apart from the
    /// anchor selection, which an undo drops. Its document is kept as an instance, so a document reopened under the
    /// same id does not take it.
    pub(crate) drawn_shape: Option<(crate::view_cmds::DocInstance, u64)>,
    /// The active shape layer whose anchors Convert Point or Direct Selection has drawn
    /// (`direct_select::shape_anchors_undrawn`). Kept apart from the anchor selection, which an undo drops.
    pub(crate) convert_drawn_shape: Option<(DocId, u64)>,
}

/// Where the focus of Direct Selection's overlay goes back to after a lend (`overlay::keep_lent_focus`).
#[derive(Clone, Copy)]
pub(crate) struct LentFocus {
    /// The document the lend was on.
    pub(crate) doc: DocId,
    /// The overlay and its part that had the focus when a hover lent it; `None` after a lent press, whose component
    /// stays selected: one of its anchors takes the focus then.
    pub(crate) part: Option<(egui::Id, PartRef)>,
}

impl Default for VectorTools {
    fn default() -> Self {
        Self {
            pen: PenTool::new(),
            shapes: ShapeDragTool::new(),
            freeform: FreeformPenTool::default(),
            path_selection: Default::default(),
            press_mods: Mods::default(),
            hover_lent: None,
            lent_focus: None,
            drawn_shape: None,
            convert_drawn_shape: None,
        }
    }
}

impl VectorTools {
    /// Takes one pane's answer for [`Self::hover_lent`]. The pane under the pointer (`over`) decides; any other only
    /// takes back its own lend, so the panes may show in any order, and not all of them in every pass.
    pub(crate) fn note_hover_lent(&mut self, pane: egui::Id, over: bool, lent: bool) {
        if over || self.hover_lent == Some(pane) {
            self.hover_lent = (over && lent).then_some(pane);
        }
    }

    /// Whether the selected tool lends Path Selection in this pass
    /// ([`crate::direct_select::lends_path_selection`]). The modifiers of the press decide it for the whole gesture;
    /// between presses the ones held now do. A drag another tool began and a path being drawn keep their tool (⌘⌥ while
    /// drawing was not measured, #25463). Direct Selection lends it over a component only: ⌘ off every one was not
    /// measured and stays its marquee (#13213). The overlay under Path Selection declares no parts, so a hover that lends
    /// it takes the keyboard focus from the overlay's anchor too: [`Self::hover_lent`] then keeps ⌘A and ⌘ arrows
    /// Direct Selection's (`direct_select::lent_select_all`, `lent_nudge`), and [`Self::lent_focus`] gives the focus back
    /// when the lend ends. `view` is the canvas's, `None` where it does not show the active document.
    pub(crate) fn path_selection_lent(&self, app: &PhotocraftApp, ctx: &egui::Context, view: Option<&CanvasView>) -> bool {
        let tool = app.ui.tool;
        if !crate::direct_select::lender(tool) {
            return false;
        }
        if self.path_selection.drag().is_some_and(|drag| drag.tool == tool) {
            return true;
        }
        let frame = craft::ui::runtime::pointer::frame(ctx);
        let mods = match (&frame.press, frame.press_mods) {
            (Some(_), Some(pressed)) => pressed,
            (None, _) if !frame.buttons.is_empty() || frame.release.is_some() => return false,
            _ => frame.mods,
        };
        let drawing = || {
            app.ui.direct_selection.editing.is_some()
                || app.ui.pen.as_ref().is_some_and(|pen| !pen.draft.knots.is_empty())
                || self.freeform.draft.is_open()
                || self.freeform.closed.is_some()
        };
        let lands = || {
            let pos = frame.press.as_ref().map(|press| press.origin).or(frame.pos);
            view.zip(pos).filter(|(view, pos)| view.rect.contains(*pos)).is_some_and(|(view, pos)| {
                let at = view.to_doc(pos);
                super::path_ops::lent_press_lands(app, [at.x, at.y])
            })
        };
        // A key that comes with ⌘ itself (injected input sends them together) is still the focused overlay's: its hover
        // lend starts on the next pass. Once the focus is noted (`lent_focus`) the app's routes have the keys.
        let key_first = || frame.press.is_none() && self.lent_focus.is_none() && craft::ui::runtime::keys::keyed(ctx);
        crate::direct_select::lends_path_selection(tool, mods)
            && (super::shapes::is_shape_tool(tool) || !drawing())
            && (tool != Tool::DirectSelection || (!key_first() && lands()))
    }
}

/// The View › Snap To kinds a Shape-tool drag snaps to: guides and the grid, not other layers' edges and centres
/// (#16864), the canvas edges (#19816), the canvas centre (#32904) or the selection (#32891), as in the reference
/// application.
const SHAPE_SNAP: SnapKinds = ShapeDragTool::PHOTOSHOP_SNAP.without(SnapKind::Bounds).without(SnapKind::Center).without(SnapKind::Selection);

/// Which of the family's tools a pass runs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Which {
    Pen,
    /// Add and Delete Anchor Point, Convert Point and Direct Selection: the path overlay takes their presses.
    Anchors(PathTool),
    Shapes,
    Freeform,
    PathSelection,
}

/// Configures the tool the app has selected from the app's options and returns which one it is.
fn configure(app: &PhotocraftApp, state: &mut VectorTools) -> Which {
    let tool = app.ui.tool;
    let o = &app.ui.tool_options;
    if super::shapes::is_shape_tool(tool) {
        let (sides, ratio) = match tool {
            Tool::Triangle => (3, 1.0),
            Tool::Star => (o.star_points.clamp(3, 20), 0.5),
            _ => (o.polygon_sides, 1.0),
        };
        let mut options = ShapeDragOptions::new(super::kind_of(tool))
            // The Triangle tool keeps its own radius (#13355).
            .corner_radius(f64::from(if tool == Tool::Triangle { o.triangle_corner_radius } else { o.corner_radius }))
            .sides(sides)
            .star_ratio(ratio)
            .line_weight(f64::from(o.line_weight))
            .mode(o.shape_mode);
        if let Some(constraints) = super::shapes::constraints_of(o, tool) {
            options = options.constraints(constraints);
        }
        // The Ellipse's gear offers the Path Options, so its live outline follows them.
        state.shapes.path_options((tool == Tool::EllipseShape).then_some(o.path_options));
        state.shapes.options(options).snapping(SHAPE_SNAP).box_pixels(crate::canvas::snap_ui::box_pixels(app)).preview(true);
        return Which::Shapes;
    }
    match tool {
        Tool::FreeformPen => {
            let admit = if freeform_locked_shape(app) {
                Admit::Locked
            } else if app.ui.pen.is_some() {
                Admit::Busy
            } else {
                Admit::Open
            };
            state.freeform.admission(admit);
            state.freeform.enter_after_stroke(pen::freeform_enter_armed(app));
            Which::Freeform
        }
        Tool::PathSelection => Which::PathSelection,
        _ => {
            let curvature = tool == Tool::CurvaturePen;
            let pen = app.ui.pen.as_ref();
            // The anchor tools run the Pen only to show the open draft (`AnchorTool::draft`).
            let anchors = crate::direct_select::path_tool(tool, Mods::NONE).filter(|t| !matches!(t, PathTool::Pen | PathTool::Curvature));
            // ⌘ makes the pointer Direct Selection: the draft is drawn and keeps its keys, but takes no presses.
            // A refused draft of another document waits for its explicit retry: no press adds to it (`cancel_stale`).
            let stale = pen.is_some_and(|p| p.commit_failed && p.owner.as_ref().is_some_and(|o| !o.valid(app)));
            let sensing = !craft::ui::runtime::pointer::mods(app.ctx()).cmd && !stale;
            let idle = pen.is_none_or(|p| p.draft.knots.is_empty());
            let carry = if curvature && idle { pen::carry_on(app) } else { None };
            state
                .pen
                .mode(if curvature { PenMode::Curvature } else { PenMode::Pen })
                .sensing(sensing)
                .auto_add_delete(!curvature && o.pen_auto_add_delete)
                .path_options(o.path_options)
                .ends(&if idle { pen::ends(app) } else { Vec::new() })
                .carry_on(carry.as_ref().map(|(key, knot, draft)| (*key, *knot, draft)))
                // A draft the selected tool did not draw (a refused one kept after a tool switch) is foreign: Delete,
                // Backspace and Undo leave its anchors to that tool (`PenPath::owns_undo`).
                .draft(pen.map(|p| if p.owns_undo(tool) { PenDraft::Own(&p.draft) } else { PenDraft::Foreign(&p.draft) }))
                .kept(pen.map_or(0, |p| p.kept));
            anchors.map_or(Which::Pen, Which::Anchors)
        }
    }
}

/// The Vector family's tool for one pass: the selected tool, configured from the app.
pub(crate) fn tool<'a>(scope: &'a ToolScope<'a>, state: &'a mut VectorTools, host: CanvasHost) -> FamilyTool<'a> {
    scope.with_app(|app| state.path_selection.end_for_other_tool(app.ui.tool));
    // A gesture the selected tool began stays its own; only a Path Selection press keeps Path Selection.
    let others_gesture = state.path_selection.drag().is_none() && ToolHost::in_gesture(scope.ctx(), host.canvas_id());
    let space = ToolHost::shown_space(scope.ctx(), host.canvas_id());
    let which = scope.with_app(|app| {
        let view = space.as_ref().map(|space| &space.view).filter(|_| app.session.active_index() == Some(host.idx));
        if !others_gesture && state.path_selection_lent(app, scope.ctx(), view) { Which::PathSelection } else { configure(app, state) }
    });
    // `&mut T` is a `CanvasTool` where `T` is (R92): the selected tool runs as it is.
    match which {
        Which::Pen => Box::new(PenPass { scope, pen: &mut state.pen, pressed: false }),
        Which::Anchors(tool @ (PathTool::DirectSelection | PathTool::DeleteAnchor)) => {
            Box::new(AnchorsPass { scope, tool, anchors: AnchorTool::new(tool).draft(&mut state.pen) })
        }
        Which::Anchors(tool) => Box::new(AnchorTool::new(tool).draft(&mut state.pen)),
        Which::Shapes => Box::new(&mut state.shapes),
        Which::Freeform => {
            scope.with_app(|app| state.freeform.path_ends(app, host.idx));
            Box::new(&mut state.freeform)
        }
        Which::PathSelection => Box::new(PathSelectionPass { scope, tool: &mut state.path_selection }),
    }
}

/// The Pen and the Curvature Pen for one pass: the framework's tool, plus the Pen's bare ↩ with nothing being drawn.
struct PenPass<'a> {
    scope: &'a ToolScope<'a>,
    pen: &'a mut PenTool,
    /// The Pen took a press in this pass: drawing may have begun though `app.ui.pen` hears of it only at `drain`.
    pressed: bool,
}

/// Direct Selection or Delete Anchor Point for one pass: the framework's anchor tool, plus the bare ↩ that puts the
/// targeted saved path away. Direct Selection's cursor off the overlay's parts is
/// `cursor_policy::direct_selection_cursor` (#13220).
struct AnchorsPass<'a> {
    scope: &'a ToolScope<'a>,
    tool: PathTool,
    anchors: AnchorTool<'a>,
}

impl CanvasTool for AnchorsPass<'_> {
    fn each_pass(&mut self, cx: &mut ToolContext<'_>) {
        self.anchors.each_pass(cx);
    }
    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        self.anchors.press(pointer, cx)
    }
    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.anchors.drag(pointer, cx);
    }
    fn release(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.anchors.release(pointer, cx);
    }
    fn hover(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.anchors.hover(pointer, cx);
    }
    fn cancel(&mut self, reason: CancelReason, cx: &mut ToolContext<'_>) {
        self.anchors.cancel(reason, cx);
    }
    fn claims(&self) -> ToolClaims {
        self.anchors.claims()
    }
    fn regions(&self) -> Vec<ToolRegion> {
        self.anchors.regions()
    }
    fn key(&mut self, key: &ToolKey, cx: &mut ToolContext<'_>) -> bool {
        if self.anchors.key(key, cx) {
            return true;
        }
        if !matches!(key, ToolKey::Submit) || cx.mods != Mods::NONE || cx.gesture_id().is_some() {
            return false;
        }
        if self.tool == PathTool::DeleteAnchor {
            return self.scope.with_app(put_targeted_path_away);
        }
        self.scope.with_app(|app| {
            let selection = &app.ui.direct_selection;
            // A transform or an overlay drag owns its confirmation; Enter here only ends an idle anchor selection.
            if app.ui.transform.is_some() || selection.editing.is_some() || selection.anchors.is_empty() || !crate::direct_select::still_valid(app, selection) {
                return false;
            }
            let name = match selection.target {
                // The Work Path goes too, selected in the Paths panel or only shown (#33499).
                Some(PathRef::Work) => Some("work".to_owned()),
                Some(PathRef::Saved(target)) if super::selected_saved_path_index(app).is_some_and(|(index, _)| index == target) => app.ui.selected_path.clone(),
                _ => None,
            };
            let Some(name) = name else { return false };
            crate::path_components::deselect_components(app);
            super::path_ops::deselect_loaded_path(app, &name);
            true
        })
    }
    fn paint(&self, draw: &Draw<'_>, cx: &ToolContext<'_>) {
        self.anchors.paint(draw, cx);
    }
    fn cursor(&self, cx: &ToolContext<'_>) -> Cursor {
        match self.tool {
            PathTool::DirectSelection => crate::canvas::cursor_policy::direct_selection_cursor(cx.mods, cx.precise()),
            _ => self.anchors.cursor(cx),
        }
    }
    fn takes(&self, button: PointerButton, mods: Mods) -> bool {
        self.anchors.takes(button, mods)
    }
    fn autoscrolls(&self) -> bool {
        self.anchors.autoscrolls()
    }
    fn autoscrolls_on_hover(&self) -> bool {
        self.anchors.autoscrolls_on_hover()
    }
    fn view_only(&self) -> bool {
        self.anchors.view_only()
    }
    fn takes_every_move(&self) -> bool {
        self.anchors.takes_every_move()
    }
    fn access(&self, cx: &ToolContext<'_>) -> Option<ToolAccess> {
        self.anchors.access(cx)
    }
    fn command_form(&self) -> ToolPath {
        self.anchors.command_form()
    }
}

/// #33466: Delete Anchor Point's bare ↩ deselects the saved path targeted in the Paths panel, with anchors selected or
/// not: its outline goes, a shown Work Path's too, and no History step is added. With no saved path targeted, the Work
/// Path and a layer's own path are left alone: not measured. The Paths panel calls it too, for the ↩ its list gets while
/// it holds the keyboard after a click on the path's row.
pub(super) fn put_targeted_path_away(app: &mut PhotocraftApp) -> bool {
    // A path being drawn or a transform owns its confirmation.
    let drawing = app.ui.pen.as_ref().is_some_and(|pen| !pen.draft.knots.is_empty());
    let busy = drawing || app.ui.transform.is_some() || app.ui.symmetry_transform.is_some() || app.ui.direct_selection.editing.is_some();
    if busy || super::selected_saved_path_index(app).is_none() {
        return false;
    }
    let Some(name) = app.ui.selected_path.clone() else { return false };
    crate::path_components::deselect_components(app);
    super::path_ops::deselect_loaded_path(app, &name);
    true
}

/// #17301: the Pen's bare ↩ with nothing being drawn and the Work Path selected (after Esc ended the path) deselects
/// it, as ↩ while drawing does (#12892): still listed in the Paths panel, but not drawn, the Make buttons greyed, no
/// History step, and the next path replaces it. A saved path, a shape layer's path, a vector mask and the Curvature
/// Pen (whose ↩ is measured only while drawing, #33412) are left alone: not measured.
fn deselect_idle_work_path(app: &mut PhotocraftApp) -> bool {
    let idle = app.ui.pen.as_ref().is_none_or(|p| p.draft.knots.is_empty());
    let has_work_path = app.session.active().is_some_and(|st| st.doc.work_path.is_some());
    if app.ui.tool != Tool::Pen || !idle || !has_work_path || app.ui.selected_path.as_deref() != Some("work") {
        return false;
    }
    pen::deselect_finished_work_path(app);
    true
}

impl CanvasTool for PenPass<'_> {
    fn each_pass(&mut self, cx: &mut ToolContext<'_>) {
        self.pen.each_pass(cx);
    }
    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        self.pressed = true;
        self.pen.press(pointer, cx)
    }
    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.pen.drag(pointer, cx);
    }
    fn release(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.pen.release(pointer, cx);
    }
    fn hover(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.pen.hover(pointer, cx);
    }
    fn cancel(&mut self, reason: CancelReason, cx: &mut ToolContext<'_>) {
        self.pen.cancel(reason, cx);
    }
    fn claims(&self) -> ToolClaims {
        self.pen.claims()
    }
    fn regions(&self) -> Vec<ToolRegion> {
        self.pen.regions()
    }
    fn key(&mut self, key: &ToolKey, cx: &mut ToolContext<'_>) -> bool {
        if self.pen.key(key, cx) {
            return true;
        }
        if self.pressed || cx.mods != Mods::NONE {
            return false;
        }
        if matches!(key, ToolKey::Submit | ToolKey::Cancel) && self.scope.with_app(super::pen_resume::end_interrupted) {
            return true;
        }
        matches!(key, ToolKey::Submit) && self.scope.with_app(deselect_idle_work_path)
    }
    fn paint(&self, draw: &Draw<'_>, cx: &ToolContext<'_>) {
        self.pen.paint(draw, cx);
    }
    fn cursor(&self, cx: &ToolContext<'_>) -> Cursor {
        self.pen.cursor(cx)
    }
    fn takes(&self, button: PointerButton, mods: Mods) -> bool {
        self.pen.takes(button, mods)
    }
    fn autoscrolls(&self) -> bool {
        self.pen.autoscrolls()
    }
    fn autoscrolls_on_hover(&self) -> bool {
        self.pen.autoscrolls_on_hover()
    }
    fn view_only(&self) -> bool {
        self.pen.view_only()
    }
    fn takes_every_move(&self) -> bool {
        self.pen.takes_every_move()
    }
    fn access(&self, cx: &ToolContext<'_>) -> Option<ToolAccess> {
        self.pen.access(cx)
    }
    fn command_form(&self) -> ToolPath {
        self.pen.command_form()
    }
}

/// Do two drafts have the same number of knots, anchors, smooth flags and closed state? Only the handles may differ.
fn same_anchors(a: &EditSubpath, b: &EditSubpath) -> bool {
    a.closed == b.closed && a.knots.len() == b.knots.len() && a.knots.iter().zip(&b.knots).all(|(x, y)| x.anchor == y.anchor && x.smooth == y.smooth)
}

/// After the run: the owner check, then what each tool reported. Every tool is drained, whichever is selected: a tool
/// switch ends the Pen's gesture with an event of the old tool.
pub(crate) fn drain(app: &mut PhotocraftApp, state: &mut VectorTools, _response: &ToolHostResponse) {
    // A live shape layer that moved under its draft since the last pass (Undo, Redo, the History panel) gives the Pen
    // the draft it has now (#12909). Here the app holds stand-in tools, so the Pen is told directly.
    if let Some(draft) = pen::sync_live_draft_from_layer(app) {
        state.pen.kept(0).replace(&draft);
    }
    cancel_stale_pen(app);
    let before = app.ui.pen.as_ref().map(|p| p.draft.clone());
    let events = state.pen.take_events();
    let presses = craft::ui::runtime::pointer::press_state(app.ctx());
    // The Curvature Pen's press on an anchor of its draft leaves the anchors alone: every other press changes them. The
    // handles may differ (the press solves the curve again, which a Ctrl/Cmd-drag left undone).
    let grabbed = presses.press.is_some()
        && events.iter().any(|e| matches!(e, PenEvent::Edit(EditEvent::Update { value, .. }) if before.as_ref().is_some_and(|b| same_anchors(b, value))));
    // Backspace or Delete on the only anchor ends the drawing; a live Curvature Pen Work Path loses that anchor too.
    let removed = app.ui.pen.clone().filter(|_| events.iter().any(|e| matches!(e, PenEvent::Finished(PenEnd::Removed))));
    apply_pen(app, events);
    if let Some(pen) = removed.filter(|_| app.ui.pen.is_none()) {
        pen::remove_live_anchor(app, &pen);
    }
    if grabbed && let Some(pen) = app.ui.pen.as_mut().filter(|p| p.curvature && (p.live_layer || p.live_path)) {
        pen.pressed_anchor = true;
    }
    // A live shape layer takes the draft's anchors once a press is over (a release, or a key that changed the draft):
    // a drag's updates make no History steps of their own (#12909).
    let changed = app.ui.pen.as_ref().map(|p| &p.draft) != before.as_ref();
    if presses.buttons.is_empty() && (changed || presses.release.is_some()) {
        pen::sync_live_layer_from_draft(app);
        pen::sync_live_path_from_draft(app);
    }
    // No button is down: the press that marked an anchor is over, even when it ended by a cancel that left the draft as it
    // was and reported no release.
    if presses.buttons.is_empty()
        && let Some(pen) = app.ui.pen.as_mut()
    {
        pen.pressed_anchor = false;
    }
    end_for_other_tool(app);
    if presses.press.is_some() {
        // The modifiers the press carried: a key let go before this pass ran still counts for the drag.
        let frame = craft::ui::runtime::pointer::frame(app.ctx());
        state.press_mods = frame.press_mods.unwrap_or(frame.mods);
    }
    for event in state.shapes.take_events() {
        match event {
            ShapeDragEvent::Draw(EditEvent::Commit { after, .. }) => {
                let mods = craft::ui::runtime::pointer::mods(app.ctx());
                // The modifiers held at the press choose the path operation (#13366, #13320): the
                // press latch in `state` carries them, so the framework's shape drag need not report them.
                super::shapes::finish_drag_pressed(app, state.shapes.kind(), &after, mods, state.press_mods);
            }
            ShapeDragEvent::Click { at, kind, .. } => {
                // The press of a box tool is not snapped to the pixel grid (its drag grows outward instead): a click
                // keeps the whole-pixel point the grid gave it.
                let outward = crate::canvas::snap_ui::box_pixels(app) == craft::draw::geometry::shape::BoxPixels::Outward;
                let at = if outward { at.round() } else { at };
                super::shapes::click(app, kind, [at.x, at.y]);
            }
            _ => {}
        }
    }
    if state.freeform.take_refused() {
        app.ui.status = tl!("Locked").into();
        app.ui.status_error = true;
    }
    // The destination is the one in effect when the trace began: this pass, as the trace's press ran in it.
    if state.freeform.owner.is_none() && (state.freeform.draft.is_open() || state.freeform.closed.is_some()) {
        state.freeform.owner = capture_pen_owner(app);
        state.freeform.target = VectorOwner::capture(app);
    }
    if state.freeform.take_entered() {
        pen::freeform_enter(app);
    }
    if let Some((points, straight, owner, target)) = state.freeform.take_finished()
        && target.is_none_or(|t| t.valid(app))
    {
        if let Some(end) = state.freeform.take_continuation() {
            pen::freeform_finish_continued(app, &points, &straight, owner, Some(end));
        } else {
            pen::freeform_finish_owned(app, &points, &straight, owner);
        }
    }
    // PLAN: assumed `PathSelectionTool::owned_by(&mut self, owner: Option<VectorOwner>)` (tools-w35, R94).
    for event in state.path_selection.take_events() {
        match event {
            PathSelectionEvent::Press { at, shift } => {
                // A press on a shape layer, off every component of the targeted saved path, targets
                // the shape: the press and the drag act on it, not on the saved path (#13270).
                let tol = crate::path_components::press_tolerance(app);
                // Any shape counts here, whatever Select: says: the press leaves the saved path alone. Which shape
                // the press selects is `path_selection_finish_snapped`'s (#13272). A lent press does so for a shape
                // that can be edited only, and not in a hole of its fill: a locked shape has nothing to take over and
                // a hole is no shape pressed, so both keep the saved path.
                let lent = crate::direct_select::lender(app.ui.tool);
                let hit = app.session.active().and_then(|st| super::pick_shape_at(&st.doc, at, tol));
                state.path_selection.press_deselects = false;
                state.path_selection.press_restores = None;
                if !lent {
                    // Before the saved path is untargeted: with one targeted the click was not measured (#27735).
                    let before = app.ui.unselected_shape_path.clone().map(|owner| (owner, app.ui.direct_selection.clone()));
                    state.path_selection.press_deselects = super::path_ops::press_shape_path(app, at, tol, shift);
                    // A press on the active shape selects its path at once; a cancelled press puts the state back.
                    if app.ui.unselected_shape_path.is_none() {
                        state.path_selection.press_restores = before;
                    }
                }
                if lent {
                    let inked = |app: &PhotocraftApp, id| app.session.active().is_some_and(|st| super::path_ops::shape_inked_at_point(&st.doc, id, at, tol));
                    if hit.is_some_and(|id| crate::direct_select::writable(app, &PathRef::Layer(id.0)) && inked(app, id)) {
                        crate::path_components::untarget_saved_path_off(app, at, tol);
                    }
                    super::path_ops::target_pressed_shape(app, at, tol);
                } else if hit.is_some() {
                    crate::path_components::untarget_saved_path_off(app, at, tol);
                }
                let on_selected = crate::path_components::press(app, at, shift);
                // The release would move another path than the pressed one (a Type Path's component): it moves nothing.
                if lent && app.ui.direct_selection.target != super::path_ops::target_path(app).map(|(target, _)| target) {
                    crate::path_components::deselect_components(app);
                }
                state.path_selection.pressed_on_selected(on_selected);
                // A lent press off every component has nothing to drag, so it gets no owner and previews nothing.
                if (!lent || app.ui.direct_selection.lent)
                    && let Some(owner) = VectorOwner::capture(app)
                {
                    state.path_selection.owned_by(owner);
                }
            }
            PathSelectionEvent::Cancel => {
                // The press also selected the component it landed on, which would end the state again.
                if let Some((owner, selection)) = state.path_selection.press_restores.take()
                    && app.ui.unselected_shape_path.is_none()
                {
                    app.ui.unselected_shape_path = Some(owner);
                    app.ui.direct_selection = selection;
                }
            }
            PathSelectionEvent::Release { start, end, snap, shift, locked, owner, duplicate, dragged } => {
                state.path_selection.press_restores = None;
                // Nor does its release move the whole path, as Path Selection's own does; a click still selects.
                let nothing_pressed =
                    crate::direct_select::lender(app.ui.tool) && !app.ui.direct_selection.lent && super::path_ops::path_selection_offset(start, end).is_some();
                if !nothing_pressed && owner.is_none_or(|o| o.valid(app)) {
                    super::path_ops::path_selection_finish_snapped(app, start, end, snap, shift, locked, duplicate);
                    // An ⌥-click was not measured, nor is a drag that came back to the press.
                    if state.path_selection.press_deselects && !duplicate && !dragged && super::path_ops::path_selection_offset(start, end).is_none() {
                        super::path_ops::deselect_shape_path(app);
                    }
                }
            }
        }
    }
    state.path_selection.end_for_other_tool(app.ui.tool);
    // The Path Selection another tool lent ends with its press, released or cancelled: that tool has no component
    // selection of its own (#25464), and a pen's ⌘ (Direct Selection) moves the anchor pressed, not the component it was
    // in (#25463). Direct Selection has one: the anchors of the component stay selected (#13213).
    if app.ui.direct_selection.lent && state.path_selection.drag().is_none() {
        if app.ui.tool == Tool::DirectSelection {
            app.ui.direct_selection.lent = false;
            // The press took the focus from the overlay: its keys act on the anchors left selected.
            state.lent_focus = app.session.active().map(|st| LentFocus { doc: st.doc.id, part: None });
            // The focus goes back in a pass after the release: run one before the next key.
            app.ctx().request_repaint();
        } else {
            crate::path_components::deselect_components(app);
        }
    }
}

/// Gives back the open draft's last anchor (Edit › Undo while a draft is open). A resumed path's own anchors are not
/// the draft's to take back: undoing past the ones added since drawing resumed drops the draft and leaves the path as it
/// was (#6593). The anchors a save put into the document are still the draft's: Undo takes the save's step back first,
/// which gives the Pen the path as it was at the save (#33131). `false` with no draft.
pub(crate) fn remove_last(app: &mut PhotocraftApp) -> bool {
    if cancel_stale_pen(app) || !super::cancel_stale(app) {
        return false;
    }
    let Some(pen) = app.ui.pen.as_ref() else { return false };
    // A live draft with no anchors of its own has nothing of its own for Undo to take: its path already holds what was
    // drawn, so the draft simply goes and History takes the real step instead, as the tool's own EmptyDraft end does
    // (#12890).
    if (pen.live_layer || pen.live_path) && pen.draft.knots.is_empty() {
        drop_draft(app);
        return false;
    }
    // A live shape layer's anchors are History steps (#12909): Undo takes back the last one the layer took. Anchors it
    // refused are the draft's alone, and the Pen takes those back first, one by one. A live Work Path is the same, one
    // step per click (#12890).
    // What decides it is the state Undo is about to take back, not the draft's length: a click and Backspace after the
    // pick-up bring the draft back to its carried anchors, and that state is a "Delete Anchor Point" (#25142). The
    // pick-up is the first state the draft's own live writes minted (`PenPath::live_steps`), so its id names it.
    let only_the_pick_up = pen.live_path
        && pen.kept > 0
        && pen.draft.knots.len() <= pen.kept
        && app.session.active().is_some_and(|st| st.history.row_id(st.history.past_len()).is_some_and(|id| pen.live_steps.first() == Some(&id)));
    // A path the Curvature Pen picked up and has not written to has no step of its own either: Undo ends it below.
    if (pen.live_layer || pen.live_path) && !pen::live_anchors_pending(app) && !pen::before_the_carry_on(app) {
        let undone = pen::undo_live_step(app);
        if only_the_pick_up {
            // Past the anchors its clicks added, Undo takes the "Pick-up Path" step back too and the draft goes with
            // it, the path staying as it was (#6593, #12890).
            drop_draft(app);
        }
        return undone;
    }
    if pen.saved {
        if pen::in_document(app, pen) {
            let draft = app.ui.pen.take();
            match pen_resume_on_undo(app) {
                Ok(true) if app.ui.pen.is_some() => return remove_last(app),
                Ok(_) => drop_draft(app),
                Err(e) => {
                    // History refused (the save still runs): the Pen keeps its path.
                    app.ui.pen = draft;
                    app.ui.status = e;
                    app.ui.status_error = true;
                }
            }
            return true;
        }
    } else if pen.resumes.as_ref().is_some_and(|r| pen.draft.knots.len() <= r.was.knots.len()) {
        drop_draft(app);
        return true;
    }
    let (draft, kept) = (pen.draft.clone(), pen.kept);
    with_pen(app, |tool| {
        tool.kept(kept).replace(&draft);
        tool.remove_last()
    })
}

/// Replaces the open draft with `draft` (an edit of it with Direct Selection): the app's copy and the Pen's. A Curvature
/// Pen draft keeps following its anchors. `false` with no draft or while a press is down. Called between passes: a call
/// inside a run would reach the stand-in tools the run left in the app.
pub(crate) fn replace_draft(app: &mut PhotocraftApp, draft: &EditSubpath) -> bool {
    replace_draft_handback(app, draft, true)
}

/// `replace_draft` for the anchor a ⌘/Ctrl-drag moved: the draft goes back as the gesture left it, so moving one
/// anchor of a Curvature Pen draft does not solve the rest of the curve again (#12757).
pub(crate) fn replace_draft_as_moved(app: &mut PhotocraftApp, draft: &EditSubpath) -> bool {
    replace_draft_handback(app, draft, false)
}

/// The draft hand-back of both routes: `solve` re-solves a Curvature Pen draft's handles, as an edit that changes
/// which anchors there are (or a path the Pen carried on) needs.
fn replace_draft_handback(app: &mut PhotocraftApp, draft: &EditSubpath, solve: bool) -> bool {
    let Some(pen) = app.ui.pen.as_mut() else { return false };
    let mut next = draft.clone();
    if pen.curvature && solve {
        next.reflow_kept(pen.kept);
    }
    pen.draft = next.clone();
    let kept = pen.kept;
    let replaced = with_pen(app, |tool| tool.kept(kept).replace(&next));
    // An edit of a live draft from the path overlay (Delete, an arrow key) is no event of the Pen's, so `drain` does not
    // write it: it goes into the live shape layer or Work Path here as its own step, unless a press is still down (its
    // release writes it).
    if craft::ui::runtime::pointer::press_state(app.ctx()).buttons.is_empty() {
        pen::sync_live_layer_from_draft(app);
        pen::sync_live_path_from_draft(app);
    }
    replaced
}

/// Runs `f` on the Pen outside a pass and applies the events it raised.
fn with_pen<R>(app: &mut PhotocraftApp, f: impl FnOnce(&mut PenTool) -> R) -> R {
    let mut tools = std::mem::take(&mut app.canvas_tools);
    let result = f(&mut tools.vector.pen);
    let events = tools.vector.pen.take_events();
    app.canvas_tools = tools;
    apply_pen(app, events);
    result
}

/// The shape the Shape tool is drawing and its kind, while a drag has begun: the outline the app paints as a preview.
pub(crate) fn shape_preview(app: &PhotocraftApp) -> Option<(ShapeKind, &ShapeGeometry)> {
    let shapes = &app.canvas_tools.vector.shapes;
    shapes.shape().map(|geometry| (shapes.kind(), geometry))
}

/// Applies one pass's Pen events in order. The Pen reports an edit's `Commit` before the `Finished` that follows it.
fn apply_pen(app: &mut PhotocraftApp, events: Vec<PenEvent>) {
    let mut committed = false;
    for event in events {
        match event {
            PenEvent::Edit(edit) => committed |= edit_draft(app, edit),
            PenEvent::Finished(end) => finish(app, end, std::mem::take(&mut committed)),
            PenEvent::Resumed(key, knot) => resume(app, key, knot),
            _ => {}
        }
    }
}

/// The app's draft, created at the first edit with the destination captured then.
fn ensure_draft(app: &mut PhotocraftApp) -> Option<&mut PenPath> {
    if app.ui.pen.is_none() {
        if app.ui.tool == Tool::CurvaturePen {
            super::pen_resume::join_interrupted(app);
        }
        let owner = capture_pen_owner(app)?;
        app.ui.pen_doc = app.session.active().map(|st| st.doc.id);
        app.ui.pen = Some(PenPath { owner: Some(owner), curvature: app.ui.tool == Tool::CurvaturePen, ..Default::default() });
    }
    app.ui.pen.as_mut()
}

/// Drops the draft; the path stays as it was.
pub(crate) fn drop_draft(app: &mut PhotocraftApp) {
    app.ui.pen = None;
    app.ui.pen_doc = None;
    if app.ui.direct_selection.target == Some(PathRef::Pen) {
        app.ui.direct_selection = Default::default();
    }
    release_draft(app);
}

/// Drops a draft whose anchors are gone: what a save put of it into the document goes too, by taking back the save's
/// step (#33131).
fn drop_removed(app: &mut PhotocraftApp) {
    while app.ui.pen.as_ref().is_some_and(|p| p.saved) {
        drop_draft(app);
        match pen_resume_on_undo(app) {
            Ok(true) => {}
            Ok(false) => break,
            Err(e) => {
                // The draft is gone, but the finish it left is remembered: Undo once History is free takes the path back.
                app.ui.status =
                    crate::i18n::fmt(tl!("{error} The path a save wrote stays in the document: Edit › Undo, once it can, takes it back."), &[("error", &e)]);
                app.ui.status_error = true;
                break;
            }
        }
    }
    drop_draft(app);
}

/// Ends the Pen's open run once the app has finished or dropped the draft itself (a commit, a menu command, a stale
/// owner): the Pen keeps the draft it is drawing until its run ends, so the next press would otherwise carry on the
/// ended draft. Inside a pass the app holds stand-in tools and this does nothing; there the Pen reported the end
/// itself.
pub(crate) fn release_draft(app: &mut PhotocraftApp) {
    app.canvas_tools.vector.pen.draft(None);
}

/// Keeps the draft the Pen reports. Drawing on deselects an anchor Auto Add put on the draft, and a shorter draft loses
/// the selection of the removed anchors. Returns whether the draft was committed (the pen ended it with anchors).
fn edit_draft(app: &mut PhotocraftApp, edit: EditEvent<EditSubpath>) -> bool {
    match edit {
        EditEvent::Begin { .. } => {
            ensure_draft(app);
            false
        }
        EditEvent::Update { value, .. } => {
            set_draft(app, value);
            false
        }
        EditEvent::Commit { after, .. } => {
            // An empty commit removes the path a resumed draft held: nothing is left to commit.
            if after.knots.is_empty() {
                drop_removed(app);
                return false;
            }
            set_draft(app, after);
            true
        }
        EditEvent::Cancel { .. } => {
            drop_removed(app);
            false
        }
        _ => false,
    }
}

fn set_draft(app: &mut PhotocraftApp, value: EditSubpath) {
    let n = value.knots.len();
    let selection_on_draft = app.ui.direct_selection.target == Some(PathRef::Pen);
    // A refused draft whose document changed since takes no press, only Delete and Backspace: it stays refused, or
    // `cancel_stale_pen` would drop all of it on the next pass instead of the one anchor (#15488).
    let stale = app.ui.pen.as_ref().and_then(|p| p.owner.as_ref()).is_some_and(|o| !o.valid(app));
    let Some(pen) = ensure_draft(app) else { return };
    if pen.draft == value {
        return;
    }
    let grew = n > pen.draft.knots.len();
    let first = pen.draft.knots.is_empty();
    // Only the first anchor changing under a path of three or more is the press that closes it with a drag. The
    // Curvature Pen's close reflows every anchor's handles: the open draft is the one before the closing update.
    if n != pen.draft.knots.len() {
        pen.before_close = None;
    } else if pen.before_close.is_none() && n >= 3 {
        let first_dragged = value.knots[1..] == pen.draft.knots[1..] && value.knots[0] != pen.draft.knots[0];
        let closing_curve = pen.curvature && value.closed && !pen.draft.closed;
        if first_dragged || closing_curve {
            pen.before_close = Some(pen.draft.clone());
        }
    }
    pen.draft = value;
    pen.commit_failed &= stale;
    if selection_on_draft {
        let ds = &mut app.ui.direct_selection;
        if grew {
            ds.anchors.clear();
            ds.segment = None;
        } else {
            ds.anchors.retain(|a| a[1] < n);
            ds.segment = ds.segment.filter(|s| s[1] + 1 < n);
        }
    }
    // In Shape mode the first anchor makes the shape layer at once (#12909); in Path mode it makes the Work Path, which
    // takes every further click as a History step of its own (#12890).
    if first {
        pen::start_live_shape(app);
        pen::start_live_path(app);
    }
}

/// The Pen ended the draft. A draft whose commit failed waits for the user: Enter or Escape on it commits again.
fn finish(app: &mut PhotocraftApp, end: PenEnd, committed: bool) {
    let waiting = app.ui.pen.as_ref().is_some_and(|p| p.commit_failed);
    let has_draft = committed || waiting;
    match end {
        PenEnd::Submit if has_draft => submit(app),
        PenEnd::Escape if has_draft => end_keeping(app),
        PenEnd::Closed if has_draft => {
            pen::pen_commit(app, true);
        }
        // A refused draft the tool ends again on a tool switch stays as it is: it waits for an explicit retry.
        PenEnd::Interrupted if committed && !waiting => end_keeping(app),
        PenEnd::Removed | PenEnd::Discarded => drop_draft(app),
        _ => {}
    }
}

/// Choosing a tool that does not work on the Pen's path finishes it, as the Pen's own end does. The tool host cancels
/// only a gesture in progress, and an open path between presses is none, so the app ends it here once the Pen no
/// longer runs.
fn end_for_other_tool(app: &mut PhotocraftApp) {
    let Some(pen) = app.ui.pen.as_ref() else { return };
    let tool = crate::tool_memory::selected(app);
    let works_on_path = matches!(
        tool,
        Tool::Pen | Tool::CurvaturePen | Tool::FreeformPen | Tool::AddAnchorPoint | Tool::DeleteAnchorPoint | Tool::PathSelection | Tool::DirectSelection
    );
    if pen.draft.knots.is_empty() || works_on_path {
        return;
    }
    // A refused draft waits for an explicit retry, except a new shape's, which is kept as the Work Path.
    let shape = pen.owner.as_ref().is_some_and(|o| o.valid(app) && matches!(o.target, super::PenTarget::Shape { .. }));
    if pen.commit_failed && !shape {
        return;
    }
    end_keeping(app);
}

/// ↩ with a Pen path in progress: finish it as an open path. Photoshop then deselects the Work Path it went into: still
/// listed in the Paths panel, but not drawn, and the next path replaces it instead of joining it (#12892). Esc
/// ([`end_keeping`]) keeps it selected. The Curvature Pen, which shares the draft, does the same (#33412).
fn submit(app: &mut PhotocraftApp) {
    // A live Work Path (#12890) already holds the finished path, down to a single anchor the commit does not write.
    let live = app.ui.pen.as_ref().is_some_and(|p| p.live_path || p.saved);
    // `None`: a stale draft was dropped or went to another document, so this one's Work Path stays selected.
    if pen::try_pen_commit(app, false).is_ok_and(|finished| finished.is_some_and(|into_work_path| live || into_work_path)) {
        pen::deselect_finished_work_path(app);
    }
}

/// End the Pen path for good (Esc, or switching to another tool): commit it, and when the document refuses that (a
/// locked shape layer or vector mask to add to…) keep it as the Work Path instead, so what was drawn is neither lost nor
/// retried on every frame. A draft even the Work Path refuses is dropped; the status bar says which happened.
fn end_keeping(app: &mut PhotocraftApp) {
    if pen::pen_commit(app, false) {
        return;
    }
    let active = app.session.active().map(|st| st.doc.id);
    if app.ui.pen_doc.is_some_and(|d| Some(d) != active) {
        // Drawn on another document that refused it (`cancel_stale`): left as it was.
        return;
    }
    let Some(pen) = app.ui.pen.clone() else { return };
    drop_draft(app);
    let draft = draft_before_finish(&pen);
    let refused = std::mem::take(&mut app.ui.status);
    let before = current_doc(app);
    let path = photocraft_engine::vector_cmds::path_json(&pen_path(&pen));
    let kept = app.run("path.set", json!({"name": "work", "op": "combine", "path": path})).is_ok();
    if kept {
        app.ui.selected_path = Some("work".into());
        // Undo gives the path back to the Pen here too (`pen_resume_on_undo`).
        remember_finish(app, draft, &before);
    }
    let outcome = if kept { tl!("The path was kept as the Work Path") } else { tl!("The path was discarded") };
    app.ui.status = format!("{refused} ({outcome})");
    app.ui.status_error = true;
}

/// A press on the end of an open path carries it on: its subpath becomes the draft, which the next pass hands to the Pen.
fn resume(app: &mut PhotocraftApp, key: u64, knot: KnotRef) {
    if app.ui.pen.as_ref().is_some_and(|p| !p.draft.knots.is_empty()) {
        return;
    }
    let Some(mut pen) = pen::resume_key(app, key, knot) else { return };
    let Some(owner) = capture_pen_owner(app) else { return };
    pen.owner = Some(owner);
    pen.curvature = app.ui.tool == Tool::CurvaturePen;
    app.ui.pen_doc = app.session.active().map(|st| st.doc.id);
    app.ui.pen = Some(pen);
    // On the Work Path that press is the step "Pick-up Path", and the path goes on being drawn live (#12890).
    pen::pick_up_live_path(app, knot.knot);
}

#[cfg(test)]
#[path = "star_alt_eyedropper_tests.rs"]
mod star_alt_eyedropper_tests;
