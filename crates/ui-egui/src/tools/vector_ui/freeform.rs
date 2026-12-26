//! The Freeform Pen on the tool host: the framework's outline draft traces the pointer, and the closed trace goes to
//! `freeform_finish_owned` after the pass.

use craft::behavior::geometry::{DraftEvent, DraftKind, DraftPoint, DraftReach, OutlineDraft};
use craft::behavior::kurbo::Point;
use craft::behavior::{CancelReason, Cursor, CursorBadge, CursorIcon, PaintedCursor, PointerButton};
use craft::draw::ui::VectorMode;
use craft::imaging::ui::select::paint_outline;
use craft::keymap::Mods;
use craft::ui::canvas::{CanvasTool, ToolAction, ToolClaims, ToolContext, ToolKey, ToolPath, ToolPointer};
use craft::ui::primitives::Draw;
use egui::Vec2;
use photocraft_doc::LayerContent;
use photocraft_doc::vector::Path;

use super::options::selected_shape;
use super::pen::pen_path_op;
use super::{PenOwner, PhotocraftApp};
use crate::direct_select::{PathRef, still_valid};
use crate::state::Tool;

/// Whether a primary press may begin a trace this pass, decided by the host from the app's state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Admit {
    /// A press begins a trace.
    #[default]
    Open,
    /// The selected shape is locked: the press is refused with a status message.
    Locked,
    /// A fitted path whose commit failed is the user's draft: another trace neither retries nor replaces it.
    Busy,
}

/// An end anchor of an open subpath of the Work Path or the selected shape: a trace that starts there continues the subpath.
#[derive(Clone, Copy)]
struct PathEnd {
    subpath: usize,
    knot: usize,
    point: Point,
    /// Direct Selection has it selected; the cursor then shows the Continue badge.
    selected: bool,
}

/// A finished trace: its points, the straight-segment indices, the pen owner and the vector owner.
type FinishedTrace = (Vec<[f64; 3]>, Vec<usize>, PenOwner, Option<super::VectorOwner>);

/// The Freeform Pen's trace between presses and its finished trace until the host drains it.
pub(crate) struct FreeformPenTool {
    /// This pass's admission rule for a press that begins a trace.
    admit: Admit,
    /// A press was refused as `Locked` since the host last asked.
    refused: bool,
    /// This pass, ↩ follows a stroke into the Work Path and deselects it (#12833); set by the host.
    enter_armed: bool,
    /// ↩ was taken while `enter_armed`, until the host asks.
    entered: bool,
    /// The trace being drawn: a drag draws freehand, ⌥ switches to straight segments.
    pub(crate) draft: OutlineDraft,
    /// The destination captured when the trace began.
    pub(crate) owner: Option<PenOwner>,
    /// The document, selected path and mode the trace began on: a release on another target commits nothing.
    pub(crate) target: Option<super::VectorOwner>,
    /// The finished trace (its points and the indices of those reached by a straight segment) until `drain` commits it.
    pub(crate) closed: Option<(Vec<Point>, Vec<usize>)>,
    /// The end points a trace can continue from, with their current selection in this pass.
    ends: Vec<PathEnd>,
    /// The subpath and its end knot the press started on, until the trace closes or cancels.
    continuation: Option<(usize, usize)>,
    /// The modifiers of the last pass, to report changes to the draft.
    mods: Mods,
}

impl Default for FreeformPenTool {
    fn default() -> Self {
        // The reach comes from the pass's slop in every pass (`each_pass`).
        Self {
            admit: Admit::Open,
            refused: false,
            enter_armed: false,
            entered: false,
            // ⇧ leaves the freehand trace as drawn, as the reference's Freeform Pen does (#12832).
            draft: OutlineDraft::new(DraftKind::Mixed, DraftReach::new(0.0, 0.0)),
            owner: None,
            target: None,
            closed: None,
            ends: Vec::new(),
            continuation: None,
            mods: Mods::NONE,
        }
    }
}

/// Refuse a Freeform stroke before drawing when its selected shape cannot be edited.
pub(crate) fn freeform_locked_shape(app: &PhotocraftApp) -> bool {
    if app.ui.tool_options.vector_mode != VectorMode::Shape || pen_path_op(&app.ui.tool_options).is_none() {
        return false;
    }
    selected_shape(&app.session).is_some_and(|id| shape_locked(app, id))
}

/// Whether the layer's locks refuse an edit of its shape.
fn shape_locked(app: &PhotocraftApp, id: photocraft_doc::LayerId) -> bool {
    app.session.active().is_some_and(|st| {
        let locks = st.doc.effective_locks(id);
        locks.all || locks.pixels
    })
}

/// The path a trace can continue: in Path mode the selected Work Path, in Shape mode with New Layer the selected shape's
/// (#33954). With another operation the trace joins that shape as a subpath of its own; a locked shape takes none.
fn continued_path(app: &PhotocraftApp) -> Option<(PathRef, &Path)> {
    if super::targeted_vector_mask_id(app).is_some() {
        return None;
    }
    let doc = &app.session.active()?.doc;
    match app.ui.tool_options.vector_mode {
        VectorMode::Path if app.ui.selected_path.as_deref() == Some("work") => Some((PathRef::Work, doc.work_path.as_ref()?)),
        VectorMode::Shape if pen_path_op(&app.ui.tool_options).is_none() => {
            let id = selected_shape(&app.session).filter(|id| !shape_locked(app, *id))?;
            let LayerContent::Shape(shape) = &doc.layer(id)?.content else { return None };
            Some((PathRef::Layer(id.0), &shape.path))
        }
        _ => None,
    }
}

impl FreeformPenTool {
    /// Sets whether a press that begins a trace is taken this pass. A press inside an open trace is always taken.
    pub(super) fn admission(&mut self, admit: Admit) {
        self.admit = admit;
    }

    /// Finds the ends of [`continued_path`] for this pass.
    pub(super) fn path_ends(&mut self, app: &PhotocraftApp, document: usize) {
        self.ends.clear();
        if self.admit != Admit::Open || app.session.active_index() != Some(document) || self.draft.is_open() {
            return;
        }
        let Some((target, path)) = continued_path(app) else { return };
        let selection = &app.ui.direct_selection;
        let path_selected = selection.target == Some(target) && still_valid(app, selection);
        for (subpath, sub) in path.subpaths.iter().enumerate() {
            if sub.closed || sub.knots.len() < 2 {
                continue;
            }
            let last = sub.knots.len() - 1;
            // Each end with the segment it closes off. The last knot comes first, as it wins a tie.
            for (knot, segment) in [(last, last - 1), (0, 0)] {
                let Some(anchor) = sub.knots.get(knot).map(|k| k.anchor) else { continue };
                let selected = path_selected && (selection.anchors.contains(&[subpath, knot]) || selection.segment == Some([subpath, segment]));
                self.ends.push(PathEnd { subpath, knot, point: Point::new(anchor.x, anchor.y), selected });
            }
        }
    }

    /// The closest endpoint within the Pen tool's usual screen-point reach; a selected one before any other.
    fn end_at(&self, pointer: &ToolPointer, cx: &ToolContext<'_>) -> Option<PathEnd> {
        if pointer.mods.alt || pointer.mods.cmd || self.draft.is_open() {
            return None;
        }
        let view = cx.space()?.view;
        self.ends
            .iter()
            .map(|end| (view.to_screen(end.point).distance(pointer.pos), end))
            .filter(|(distance, _)| *distance <= cx.slop)
            .min_by(|(a, end_a), (b, end_b)| end_b.selected.cmp(&end_a.selected).then(a.total_cmp(b)))
            .map(|(_, end)| *end)
    }

    /// Whether ⌘ (Ctrl off the Mac) makes the pointer the temporary Direct Selection tool, which draws nothing (#27206).
    /// The path overlay takes that press where a path shows, so this decides it without one. Not measured, so as before:
    /// ⌘ in a trace already begun, and ⌘⌥.
    fn directs(&self, mods: Mods) -> bool {
        mods.cmd && !mods.alt && !self.draft.is_open()
    }

    /// Whether a press was refused for a locked shape since the last call; the host words the refusal.
    pub(super) fn take_refused(&mut self) -> bool {
        std::mem::take(&mut self.refused)
    }

    /// Sets whether ↩ after the last stroke is the tool's this pass ([`super::pen::freeform_enter_armed`]).
    pub(super) fn enter_after_stroke(&mut self, armed: bool) {
        self.enter_armed = armed;
    }

    /// Whether ↩ was taken after a stroke since the last call; the host deselects the Work Path.
    pub(super) fn take_entered(&mut self) -> bool {
        std::mem::take(&mut self.entered)
    }

    /// Keeps what the draft reported: a closed trace waits for the host.
    fn apply(&mut self, event: Option<DraftEvent>) {
        if let Some(DraftEvent::Closed { points, straight, .. }) = event {
            self.closed = Some((points, straight));
        }
    }

    /// The finished trace as the points `freeform_finish_owned` takes, with its straight-segment indices and owner.
    pub(super) fn take_finished(&mut self) -> Option<FinishedTrace> {
        let (points, straight) = self.closed.take()?;
        let owner = self.owner.take()?;
        Some((points.iter().map(|p| [p.x, p.y, 1.0]).collect(), straight, owner, self.target.take()))
    }

    /// The subpath and end knot chosen at press time, consumed with the finished trace.
    pub(super) fn take_continuation(&mut self) -> Option<(usize, usize)> {
        self.continuation.take()
    }
}

/// The draft's sample for a pointer, in document units.
fn sample(pointer: &ToolPointer, cx: &ToolContext<'_>) -> Option<DraftPoint> {
    let view = cx.space()?.view;
    Some(DraftPoint::new(view.to_doc(pointer.pos), pointer.mods, view.zoom))
}

impl CanvasTool for FreeformPenTool {
    /// Takes the reach and passes a change of the held modifiers to the draft (releasing ⌥ with the button up closes).
    fn each_pass(&mut self, cx: &mut ToolContext<'_>) {
        self.draft.set_reach(DraftReach::new(f64::from(cx.slop), f64::from(cx.slop)));
        if cx.mods != self.mods {
            self.mods = cx.mods;
            let event = self.draft.mods_changed(cx.mods);
            self.apply(event);
        }
    }

    fn claims(&self) -> ToolClaims {
        if self.draft.takes_retract() { ToolClaims::NONE.keyboard().deletes() } else { ToolClaims::NONE }
    }

    /// The primary button unless ⌘ makes it Direct Selection's ([`Self::directs`]), the secondary between straight-segment
    /// clicks (it retracts the last vertex).
    fn takes(&self, button: PointerButton, mods: Mods) -> bool {
        (button == PointerButton::Primary && !self.directs(mods)) || (button == PointerButton::Secondary && self.draft.takes_retract())
    }

    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        if pointer.button == PointerButton::Secondary {
            self.draft.retract();
            return ToolAction::Done;
        }
        if !self.draft.is_open() {
            match self.admit {
                Admit::Open => {}
                Admit::Locked => {
                    self.refused = true;
                    return ToolAction::Ignored;
                }
                Admit::Busy => return ToolAction::Ignored,
            }
        }
        let Some(at) = sample(pointer, cx) else { return ToolAction::Ignored };
        if !self.draft.is_open() {
            // Selected or not (#33227).
            self.continuation = self.end_at(pointer, cx).map(|end| (end.subpath, end.knot));
        }
        // With nothing selected, ⌥ starts straight segments at once: the Freeform Pen never subtracts.
        let event = if self.draft.is_open() && pointer.clicks >= 2 { self.draft.close() } else { self.draft.press(at, false) };
        self.apply(event);
        ToolAction::Claimed
    }

    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        if let Some(at) = sample(pointer, cx) {
            let event = self.draft.drag(at);
            self.apply(event);
        }
    }

    /// The release closes a freehand trace unless straight segments are on; a click draws nothing.
    fn release(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        if let Some(at) = sample(pointer, cx) {
            let event = self.draft.release(at);
            self.apply(event);
        }
    }

    /// Between clicks the rubber band follows the pointer; it never adds a vertex.
    fn hover(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        if let Some(at) = sample(pointer, cx)
            && self.draft.hover(at).is_some()
        {
            cx.request_repaint();
        }
    }

    /// Escape during a drag, a lost pointer or `ToolHost::cancel` drops the trace without a path.
    fn cancel(&mut self, _reason: CancelReason, _cx: &mut ToolContext<'_>) {
        self.draft.cancel();
        self.owner = None;
        self.target = None;
        self.continuation = None;
    }

    /// Between clicks: Enter closes, Escape cancels, Backspace and Delete retract.
    /// Right after a stroke into the Work Path, Enter is the tool's too (#12833).
    fn key(&mut self, key: &ToolKey, _cx: &mut ToolContext<'_>) -> bool {
        if !self.draft.takes_retract() {
            // Not while a trace is still held (its release commits it into the selected Work Path).
            if matches!(key, ToolKey::Submit) && self.enter_armed && !self.draft.is_open() {
                self.enter_armed = false;
                self.entered = true;
                return true;
            }
            return false;
        }
        match key {
            ToolKey::Submit => {
                let event = self.draft.close();
                self.apply(event);
            }
            ToolKey::Cancel => {
                self.draft.cancel();
                self.owner = None;
                self.target = None;
                self.continuation = None;
            }
            ToolKey::Delete { .. } => {
                self.draft.retract();
            }
            _ => return false,
        }
        true
    }

    fn paint(&self, draw: &Draw<'_>, cx: &ToolContext<'_>) {
        paint_outline(&self.draft, draw, cx);
    }

    fn cursor(&self, cx: &ToolContext<'_>) -> Cursor {
        if cx.precise() {
            return Cursor::Painted(PaintedCursor::Crosshair);
        }
        if cx.pointer.as_ref().and_then(|pointer| self.end_at(pointer, cx)).is_some_and(|end| end.selected) {
            return Cursor::Painted(PaintedCursor::tool(crate::icons::tool_icon(Tool::FreeformPen), FREEFORM_NIB, Some(CursorBadge::Continue)));
        }
        if cx.pointer.is_some() && self.directs(cx.mods) {
            return Cursor::Painted(PaintedCursor::arrow(true));
        }
        if cx.pointer.is_none() || cx.mods.alt || cx.mods.cmd {
            return Cursor::System(CursorIcon::Default);
        }
        Cursor::Painted(PaintedCursor::tool(crate::icons::tool_icon(Tool::FreeformPen), FREEFORM_NIB, None))
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Freehand("the Path commands take the same trace as points")
    }
}

/// The Freeform Pen icon's nib tip in its 24-unit box (`pen_freeform`: the pen drawn at 0.86 scale, moved by (1, 3.2),
/// its tip at (2.3, 2.3)). The plain cursor and the Continue cursor over a selected path end both put it on the
/// pointer (#16990).
const FREEFORM_NIB: Vec2 = Vec2::new(3.0, 5.0);

#[cfg(test)]
#[path = "freeform_pen_tests.rs"]
mod freeform_pen_tests;

#[cfg(test)]
#[path = "freeform_continue_endpoint_tests.rs"]
mod freeform_continue_endpoint_tests;

#[cfg(test)]
#[path = "freeform_cursor_tests.rs"]
mod freeform_cursor_tests;

#[cfg(test)]
#[path = "../freeform_pen_ctrl_tests.rs"]
mod freeform_pen_ctrl_tests;
