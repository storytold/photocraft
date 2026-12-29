//! The selection family: the Marquees, the Lasso, the Polygonal Lasso, the Magnetic Lasso and the Magic Wand.
//!
//! The framework tools draw their outlines and report [`SelectEvent`]s; this module wraps them for the host
//! ([`tool`]), turns the events into engine commands after the run ([`drain`]), and answers the questions other
//! parts of the app ask about a selection under way ([`SelectionTools::outline_open`], [`SelectionTools::drag_offset`],
//! [`shown_offset`], [`floating_outline`]).

use std::cell::RefCell;

use craft::behavior::geometry::{Constraint, SelectionOperation, SnapKind};
use craft::behavior::kurbo::{Point, Rect, Vec2};
use craft::behavior::{CancelReason, Cursor, CursorIcon, EditEvent, Mixed, PaintedCursor, PixelSize, PointerButton, PointerGlyph};
use craft::imaging::ui::select::{
    DragKind, LassoTool, MagneticLassoTool, MarqueeKind, MarqueeTool, PolygonLassoTool, PressRule, SelectEvent, SelectPhase, SelectSnap, SelectionDrag,
    SelectionProbe, SelectionShape, drag_kind,
};
use craft::keymap::Mods;
use craft::ui::canvas::{CanvasTool, ToolAccess, ToolAction, ToolClaims, ToolContext, ToolHostResponse, ToolKey, ToolPath, ToolPointer};
use craft::ui::primitives::Draw;
use photocraft_doc::DocId;
use serde_json::{Value, json};

use super::{FamilyTool, ToolScope};
use crate::PhotocraftApp;
use crate::canvas::document_display::CanvasHost;
use crate::magnetic_lasso_ui::{self, PcEdges};
use crate::state::{MarqueeOptions, Tool};

/// The snap targets of the selection tools, as in the reference application: a drawn rectangle or ellipse marquee's
/// corners snap to guides and the grid, but not to other layers' edges and centres, the canvas edge (#16862) or the
/// canvas centre (#32904), nor to the selection, which `snap_ui::options` leaves out of the targets (#28094); a dragged
/// selection outline snaps to guides, the grid and the canvas edges and centre but not to other layers' edges or
/// centres (#16863). The Magnetic Lasso drags no selection.
const SNAP: SelectSnap = {
    let mut snap = SelectSnap::PHOTOSHOP;
    snap.draw = snap.draw.without(SnapKind::Center);
    snap
};

/// The state of every selection tool, kept across passes in `CanvasTools`.
pub(crate) struct SelectionTools {
    /// The Rectangular, Elliptical, Single Row and Single Column Marquees.
    pub(crate) marquee: MarqueeTool,
    /// The Lasso.
    pub(crate) lasso: LassoTool,
    /// The canvas that began the Lasso, Polygonal Lasso or Magnetic Lasso outline, including when Alt keeps a Lasso
    /// outline open between clicks; the other canvases run an idle tool (#16913, #26498).
    outline_canvas: Option<(DocId, Option<u64>)>,
    /// The Polygonal Lasso.
    pub(crate) polygon: PolygonLassoTool,
    /// The Magnetic Lasso.
    pub(crate) magnetic: MagneticLassoTool<PcEdges>,
    /// The Magic Wand.
    pub(crate) wand: WandState,
    /// The refusal message of the running pixel drag has been shown (it shows once per drag, at the first move).
    lock_prompted: bool,
    /// A plain New-mode line press may deselect on a click. Floating pieces keep their drop
    /// behavior, and the framework's release events still decide whether this was a click.
    line_click_deselect: bool,
    /// The screen point of the running press while the pointer has stayed within the click slop;
    /// `None` once it went further. The marquee reports a line drag that returns to its start like
    /// a click, so only this tells the two apart.
    line_press: Option<egui::Pos2>,
    rectangle: RectangleState,
}

impl Default for SelectionTools {
    fn default() -> Self {
        let mut marquee = MarqueeTool::new(MarqueeKind::Rectangle);
        marquee.snapping(SNAP);
        let mut lasso = LassoTool::new();
        lasso.snapping(SNAP);
        let mut polygon = PolygonLassoTool::new();
        polygon.snapping(SNAP);
        // PLAN: assumed `PcEdges: Default` (tools-w64).
        let mut magnetic = MagneticLassoTool::new(PcEdges::default());
        magnetic.snapping(SNAP);
        Self {
            marquee,
            lasso,
            outline_canvas: None,
            polygon,
            magnetic,
            wand: WandState::default(),
            lock_prompted: false,
            line_click_deselect: false,
            line_press: None,
            rectangle: RectangleState::default(),
        }
    }
}

impl SelectionTools {
    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(crate) fn hold_rectangle_result_for_test(
        &mut self,
        document: u64,
        selection: &photocraft_raster::Surface,
    ) -> std::sync::mpsc::Sender<Result<bool, ()>> {
        let key = (document, selection.generation(), photocraft_raster::spill::read_error_generation());
        let (sender, receiver) = std::sync::mpsc::channel();
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.rectangle.ready = None;
        self.rectangle.running = Some(RunningRectangle { key, receiver, cancel });
        sender
    }

    /// Cancel obsolete work when the boundary test is no longer needed.
    pub(crate) fn cancel_rectangle_scan(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(running) = &self.rectangle.running {
            running.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.rectangle.running = None;
        }
    }

    /// Discard a lasso outline when its document or window closes.
    pub(crate) fn retain_lasso_canvas(&mut self, keep: impl FnOnce(DocId, Option<u64>) -> bool) {
        if self.outline_canvas.is_some_and(|(doc, window)| !keep(doc, window)) {
            self.lasso.reset();
            self.polygon.reset();
            self.magnetic.reset();
            self.outline_canvas = None;
        }
    }

    /// A Lasso, Polygonal Lasso or Magnetic Lasso outline is open.
    pub(crate) fn outline_open(&self) -> bool {
        [self.lasso.phase(), self.polygon.phase(), self.magnetic.phase()].iter().any(|p| matches!(p, SelectPhase::Outline { .. }))
    }

    /// A Lasso outline is open: its button is held, or Alt keeps it open between straight segments.
    pub(crate) fn lasso_open(&self) -> bool {
        matches!(self.lasso.phase(), SelectPhase::Outline { .. })
    }

    /// A Polygonal or Magnetic Lasso outline being drawn hides the selection it replaces.
    pub(crate) fn replaces_selection(&self) -> bool {
        self.polygon.replaces_selection() || self.magnetic.replaces_selection()
    }

    /// Whether the open Polygonal or Magnetic Lasso outline hides the selection of document `doc` in window `window`
    /// (`None`: the main document area): only in the canvas that owns the outline, the one that draws it (#26498).
    pub(crate) fn replaces_selection_on(&self, doc: DocId, window: Option<u64>) -> bool {
        self.replaces_selection() && self.outline_canvas.is_none_or(|owner| owner == (doc, window))
    }

    /// Ends the open outline of every lasso that is not `tool`, without a command: an outline lasts while its own tool
    /// is the selected one. The document is the draft's own check (`OutlineDraft::for_document`, each pass of its tool).
    pub(crate) fn end_outlines_but(&mut self, tool: Tool) {
        if !matches!(which(tool), Which::Lasso | Which::Polygon | Which::Magnetic) {
            self.outline_canvas = None;
        }
        if tool != Tool::Lasso {
            self.lasso.reset();
        }
        if tool != Tool::PolygonLasso {
            self.polygon.reset();
        }
        if tool != Tool::MagneticLasso {
            self.magnetic.reset();
        }
    }

    /// The offset of a pixel drag, whose kind stays latched when Command is released.
    pub(crate) fn pixel_drag_offset(&self) -> Option<(i32, i32)> {
        [self.marquee.phase(), self.lasso.phase(), self.polygon.phase(), self.magnetic.phase(), self.wand.drag.phase()].into_iter().find_map(
            |phase| match phase {
                SelectPhase::Dragging(drag) if matches!(drag.kind, DragKind::Pixels { .. }) => Some((drag.delta[0], drag.delta[1])),
                _ => None,
            },
        )
    }

    /// Whether the selected tool is drawing a new marquee or lasso outline.
    pub(super) fn creating(&self, tool: Tool, mods: Mods) -> bool {
        match which(tool) {
            Which::Marquee => matches!(self.marquee.phase(), SelectPhase::Marquee { .. }),
            Which::Lasso => self.lasso_open(),
            Which::Magnetic => matches!(self.magnetic.phase(), SelectPhase::Outline { .. }),
            Which::Polygon => mods.alt && matches!(self.polygon.phase(), SelectPhase::Outline { .. }),
            Which::Wand => false,
        }
    }

    /// The whole-pixel offset of the selection drag in progress, from the tool that runs it.
    pub(crate) fn drag_offset(&self) -> Option<(i32, i32)> {
        [self.marquee.phase(), self.lasso.phase(), self.polygon.phase(), self.magnetic.phase(), self.wand.drag.phase()].into_iter().find_map(drag_delta)
    }

    /// [`Self::drag_offset`] of a drag of the outline. A drag of the pixels shows its floating piece's offset instead,
    /// and nothing moves when the cut was refused.
    fn outline_drag_offset(&self) -> Option<(i32, i32)> {
        [self.marquee.phase(), self.lasso.phase(), self.polygon.phase(), self.magnetic.phase(), self.wand.drag.phase()]
            .into_iter()
            .filter(|phase| matches!(phase, SelectPhase::Dragging(SelectionDrag { kind: DragKind::Outline, .. })))
            .find_map(drag_delta)
    }
}

/// The whole-pixel offset of a selection drag in `phase`, if one is under way.
pub(crate) fn drag_delta(phase: SelectPhase) -> Option<(i32, i32)> {
    match phase {
        SelectPhase::Dragging(drag) => Some((drag.delta[0], drag.delta[1])),
        _ => None,
    }
}

/// The cursor over a selection a press would move: the arrow with a small dashed rectangle (#12572). The framework's
/// tools ask for the system move cursor there and for nothing else, so that one is replaced; every other cursor stays.
pub(crate) fn move_selection_cursor(cursor: Cursor) -> Cursor {
    if cursor == Cursor::System(CursorIcon::Move) {
        return PaintedCursor::pointer_tool(PointerGlyph::Arrow, crate::icons::tool_icon(Tool::RectMarquee)).into();
    }
    cursor
}

/// The drag of a press inside the selection for the app's own tools that select (the Magic Wand, and Object Selection
/// with Object Finder on): a marquee runs it, so one mechanism drags every selection, and its events go through
/// [`apply`] like the marquee's own. The tool decides which presses it gets.
pub(crate) struct InsideSelectionDrag {
    /// Runs the outline and pixel drags.
    marquee: MarqueeTool,
    /// `marquee` owns the gesture, from its press to its release or cancel.
    active: bool,
    /// The refusal message of the running pixel drag has been shown.
    lock_prompted: bool,
}

impl Default for InsideSelectionDrag {
    fn default() -> Self {
        let mut marquee = MarqueeTool::new(MarqueeKind::Rectangle);
        marquee.snapping(SNAP);
        Self { marquee, active: false, lock_prompted: false }
    }
}

impl InsideSelectionDrag {
    /// The options bar's operation, which decides whether a plain press inside the selection drags the outline.
    pub(crate) fn operation(&mut self, bar: SelectionOperation) {
        self.marquee.operation(bar);
    }

    /// The drag owns the gesture.
    pub(crate) fn active(&self) -> bool {
        self.active
    }

    /// Where the drag is, for [`SelectionTools::drag_offset`] and the retouch family's offset.
    pub(crate) fn phase(&self) -> SelectPhase {
        self.marquee.phase()
    }

    pub(crate) fn each_pass(&mut self, probe: &dyn SelectionProbe, cx: &mut ToolContext<'_>) {
        self.marquee.pass(probe).each_pass(cx);
    }

    /// Starts the drag; the caller has checked that the press is inside the selection and drags it.
    pub(crate) fn press(&mut self, probe: &dyn SelectionProbe, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        let action = self.marquee.pass(probe).press(pointer, cx);
        self.active = action == ToolAction::Claimed;
        action
    }

    pub(crate) fn drag(&mut self, probe: &dyn SelectionProbe, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        if self.active {
            self.marquee.pass(probe).drag(pointer, cx);
        }
    }

    pub(crate) fn release(&mut self, probe: &dyn SelectionProbe, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        if std::mem::take(&mut self.active) {
            self.marquee.pass(probe).release(pointer, cx);
        }
    }

    pub(crate) fn cancel(&mut self, probe: &dyn SelectionProbe, reason: CancelReason, cx: &mut ToolContext<'_>) {
        if std::mem::take(&mut self.active) {
            self.marquee.pass(probe).cancel(reason, cx);
        }
    }

    /// The marquee's cursor over the selection: the move-selection cursor for the outline, kept while the drag runs.
    /// The marquees' own plain arrow during the drag (#18122) was measured only for them, so these tools keep the
    /// move-selection cursor.
    pub(crate) fn cursor(&mut self, probe: &dyn SelectionProbe, cx: &ToolContext<'_>) -> Cursor {
        if let SelectPhase::Dragging(SelectionDrag { kind: DragKind::Outline, .. }) = self.phase() {
            return move_selection_cursor(CursorIcon::Move.into());
        }
        move_selection_cursor(self.marquee.pass(probe).cursor(cx))
    }

    /// Runs what the drag reported during the run; `tool` is the tool whose drag it was.
    pub(crate) fn drain(&mut self, app: &mut PhotocraftApp, tool: Tool) {
        for event in self.marquee.take_events() {
            apply(app, &mut self.lock_prompted, tool, event);
        }
    }
}

/// The Magic Wand: a click tool of the app. A press inside the selection that drags it runs on `drag`; any other press
/// is a click, answered after the run.
#[derive(Default)]
pub(crate) struct WandState {
    /// The drag of a press inside the selection.
    drag: InsideSelectionDrag,
    /// The clicks of this pass, for [`drain`].
    clicks: Vec<WandClick>,
}

/// A Magic Wand click: where, and how it combines with the selection.
struct WandClick {
    at: Point,
    operation: SelectionOperation,
}

type RectangleKey = (u64, u64, u64);

#[cfg(not(target_arch = "wasm32"))]
struct RunningRectangle {
    key: RectangleKey,
    receiver: std::sync::mpsc::Receiver<Result<bool, ()>>,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

#[cfg(target_arch = "wasm32")]
struct RunningRectangle {
    key: RectangleKey,
    scan: crate::canvas::rectangle_classifier::RectangleScan,
}

/// Cached rectangle classification. A result is accepted only for the exact document, pixel and scratch generations.
#[derive(Default)]
struct RectangleState {
    ready: Option<(RectangleKey, bool)>,
    running: Option<RunningRectangle>,
}

impl RectangleState {
    fn poll(&mut self, document: u64, selection: &photocraft_raster::Surface, ctx: &egui::Context) -> bool {
        let key = (document, selection.generation(), photocraft_raster::spill::read_error_generation());
        if self.ready.is_some_and(|(k, _)| k != key) {
            self.ready = None;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(running) = &self.running {
            if running.key != key {
                running.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            match running.receiver.try_recv() {
                Ok(result) => {
                    if running.key == key && !running.cancel.load(std::sync::atomic::Ordering::Relaxed) {
                        self.ready = Some((key, result.unwrap_or(false)));
                    }
                    self.running = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    if running.key == key && !running.cancel.load(std::sync::atomic::Ordering::Relaxed) {
                        self.ready = Some((key, false));
                    }
                    self.running = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        #[cfg(target_arch = "wasm32")]
        if let Some(running) = &mut self.running {
            if running.key != key {
                self.running = None;
            } else {
                match running.scan.step(2) {
                    Ok(Some(value)) => {
                        self.ready = Some((key, value));
                        self.running = None;
                    }
                    Err(()) => {
                        self.ready = Some((key, false));
                        self.running = None;
                    }
                    Ok(None) => {}
                }
            }
        }
        if let Some((_, value)) = self.ready {
            return value;
        }
        if self.running.is_none() {
            let scan = crate::canvas::rectangle_classifier::RectangleScan::new(selection.clone());
            #[cfg(not(target_arch = "wasm32"))]
            {
                let (tx, rx) = std::sync::mpsc::channel();
                let wake = ctx.clone();
                let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                let worker_cancel = cancel.clone();
                if std::thread::Builder::new()
                    .name("selection-shape".into())
                    .spawn(move || {
                        let mut scan = scan;
                        let result = loop {
                            if worker_cancel.load(std::sync::atomic::Ordering::Relaxed) {
                                break Err(());
                            }
                            match scan.step(8) {
                                Ok(Some(value)) => break Ok(value),
                                Ok(None) => {}
                                Err(()) => break Err(()),
                            }
                        };
                        let _ = tx.send(result);
                        wake.request_repaint();
                    })
                    .is_ok()
                {
                    self.running = Some(RunningRectangle { key, receiver: rx, cancel });
                } else {
                    self.ready = Some((key, false));
                }
            }
            #[cfg(target_arch = "wasm32")]
            {
                self.running = Some(RunningRectangle { key, scan });
            }
        }
        // Web advances its scan on a later frame; a native worker wakes the UI on completion.
        #[cfg(target_arch = "wasm32")]
        ctx.request_repaint_after(std::time::Duration::from_millis(16));
        false
    }
}

/// The active document as the selection tools ask about it. It owns a snapshot (the selection's tiles are shared, so
/// the copy is cheap) because the tool scope lends the app only inside a closure.
pub(crate) struct PcSelection {
    document: u64,
    size: PixelSize,
    has_selection: bool,
    selection: Option<photocraft_raster::Surface>,
    /// The selection's inside test is shifted one pixel left and up (#18123): measured only for a hard-edged
    /// rectangle at 100% zoom, so other zooms, feathered edges, other shapes and lines one pixel wide or high
    /// (#33023) keep the plain test.
    shifted: bool,
    piece: Option<Piece>,
    /// The active layer is a type layer: Cmd inside the selection shows the Move tool cursor, not the scissors (#18121).
    type_layer: bool,
}

/// A floating piece: where it is shown and the outline of its pixels.
struct Piece {
    offset: (i32, i32),
    /// It has moved at least once, so its drop makes the outline the selection.
    moved: bool,
    outline: Option<photocraft_raster::Surface>,
}

impl PcSelection {
    /// The snapshot of the active document.
    pub(crate) fn of(app: &PhotocraftApp) -> Self {
        let st = app.session.active();
        let (document, size) = st.map_or((0, PixelSize::new(0, 0)), |st| {
            let b = st.doc.bounds();
            (st.doc.id.0 ^ app.session.active_generation(), PixelSize::new(b.width(), b.height()))
        });
        let piece = st.and_then(photocraft_engine::float_cmds::floating).map(|f| {
            let (outline, offset) = f.outline_at_offset();
            Piece { offset, moved: f.moved, outline: outline.cloned() }
        });
        let selection = st.and_then(|st| st.doc.selection.clone());
        let type_layer = st.and_then(|st| st.doc.layer(st.active_layer?)).is_some_and(|l| matches!(l.content, photocraft_doc::LayerContent::Text(_)));
        Self {
            document,
            size,
            has_selection: selection.as_ref().is_some_and(|s| s.default_pixel().first().is_some_and(|v| *v > 0.0)) || crate::tool_feedback::has_selection(app),
            selection,
            shifted: false,
            piece,
            type_layer,
        }
    }

    #[cfg(test)]
    pub(crate) fn classified_for_test(app: &PhotocraftApp) -> Self {
        let mut probe = Self::of(app);
        if app.current_zoom() == 1.0
            && let Some(selection) = &probe.selection
        {
            let mut scan = crate::canvas::rectangle_classifier::RectangleScan::new(selection.clone());
            loop {
                match scan.step(8) {
                    Ok(Some(value)) => {
                        probe.shifted = value;
                        break;
                    }
                    Ok(None) => {}
                    Err(()) => break,
                }
            }
        }
        probe
    }
}

/// Does selection surface `sel` cover document point `at`, tested `shift` document pixels left and up?
///
/// With a shift of one (#18123) the move-selection cursor starts on the second selected column/row, and still
/// shows one pixel past the last selected.
fn covers(sel: &photocraft_raster::Surface, at: Point, shift: i32) -> bool {
    let mut v = [0.0f32];
    let x = (at.x.floor() as i32).saturating_sub(shift);
    let y = (at.y.floor() as i32).saturating_sub(shift);
    sel.read_pixel(x, y, &mut v);
    v[0] > 0.0
}

impl SelectionProbe for PcSelection {
    fn document(&self) -> u64 {
        self.document
    }

    fn size(&self) -> PixelSize {
        self.size
    }

    fn has_selection(&self) -> bool {
        self.has_selection
    }

    fn inside_selection(&self, at: Point) -> bool {
        self.selection.as_ref().is_some_and(|sel| {
            let implicit = sel.default_pixel().first().is_some_and(|v| *v > 0.0);
            (!implicit || (at.x >= 0.0 && at.y >= 0.0 && at.x < f64::from(self.size.width) && at.y < f64::from(self.size.height)))
                && covers(sel, at, i32::from(self.shifted))
        })
    }

    /// The bounds a drag of the outline snaps: with a floating piece, those the selection has once the piece drops
    /// (`float_cmds::selection_after_drop`).
    fn bounds(&self) -> Option<Rect> {
        let piece = self.piece.as_ref().filter(|piece| piece.moved);
        let s = piece.and_then(|piece| piece.outline.as_ref()).or(self.selection.as_ref())?;
        let (dx, dy) = piece.map_or((0, 0), |piece| piece.offset);
        let offset = Vec2::new(f64::from(dx), f64::from(dy));
        if s.default_pixel().first().is_some_and(|v| *v > 0.0) {
            return Some(Rect::new(0.0, 0.0, f64::from(self.size.width), f64::from(self.size.height)) + offset);
        }
        let b = s.content_bounds();
        let shown = Rect::new(f64::from(b.x0), f64::from(b.y0), f64::from(b.x1), f64::from(b.y1));
        (!b.is_empty()).then(|| shown + offset)
    }

    fn floating(&self) -> bool {
        self.piece.is_some()
    }

    fn on_floating(&self, at: Point) -> bool {
        let Some(piece) = &self.piece else { return self.inside_selection(at) };
        let at = Point::new(at.x - f64::from(piece.offset.0), at.y - f64::from(piece.offset.1));
        // A layer-mask piece has no outline of its own and reads the selection, unshifted like every floating piece.
        piece.outline.as_ref().or(self.selection.as_ref()).is_some_and(|outline| covers(outline, at, 0))
    }

    fn uncut_layer_cursor(&self) -> Option<Cursor> {
        // The Move tool's arrow with the four-way cross (#16819).
        self.type_layer.then(|| Cursor::Painted(PaintedCursor::pointer_tool(PointerGlyph::Arrow, crate::icons::tool_icon(Tool::Move))))
    }
}

/// Which selection tool runs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Which {
    Marquee,
    Lasso,
    Polygon,
    Magnetic,
    Wand,
}

fn which(tool: Tool) -> Which {
    match tool {
        Tool::Lasso => Which::Lasso,
        Tool::PolygonLasso => Which::Polygon,
        Tool::MagneticLasso => Which::Magnetic,
        Tool::MagicWand => Which::Wand,
        _ => Which::Marquee,
    }
}

fn marquee_kind(tool: Tool) -> MarqueeKind {
    match tool {
        Tool::EllipseMarquee => MarqueeKind::Ellipse,
        Tool::SingleRowMarquee => MarqueeKind::SingleRow,
        Tool::SingleColumnMarquee => MarqueeKind::SingleColumn,
        _ => MarqueeKind::Rectangle,
    }
}

fn marquee_tool(kind: MarqueeKind) -> Tool {
    match kind {
        MarqueeKind::Ellipse => Tool::EllipseMarquee,
        MarqueeKind::SingleRow => Tool::SingleRowMarquee,
        MarqueeKind::SingleColumn => Tool::SingleColumnMarquee,
        _ => Tool::RectMarquee,
    }
}

/// The selection family's tool for this pass. Before each run the options bar's operation and style are set on the
/// tools.
pub(crate) fn tool<'a>(scope: &'a ToolScope<'a>, state: &'a mut SelectionTools, host: CanvasHost) -> FamilyTool<'a> {
    let (mut probe, tool, bar, constraint, zoom, canvas) = scope.with_app(|app| {
        let tool = app.ui.tool;
        if tool == Tool::MagneticLasso {
            // PLAN: assumed `magnetic_lasso_ui::prepare(app: &mut PhotocraftApp, tool: &mut MagneticLassoTool<PcEdges>)` (tools-w64).
            magnetic_lasso_ui::prepare(app, &mut state.magnetic);
        }
        (
            PcSelection::of(app),
            tool,
            crate::tool_feedback::selection_op(tool, app.ui.tool_options.selection_mode(tool), Mods::NONE, true),
            app.ui.tool_options.marquee(tool).map_or(Constraint::Free, MarqueeOptions::constraint),
            app.current_zoom(),
            app.session.documents().get(host.idx).map(|state| (state.doc.id, host.window)),
        )
    });
    if zoom == 1.0
        && matches!(tool, Tool::RectMarquee | Tool::EllipseMarquee | Tool::SingleRowMarquee | Tool::SingleColumnMarquee)
        && let Some(selection) = &probe.selection
    {
        if let Some(bounds) = selection.known_solid_selection() {
            state.cancel_rectangle_scan();
            probe.shifted = crate::canvas::rectangle_classifier::takes_shift(bounds);
        } else {
            probe.shifted = state.rectangle.poll(probe.document, selection, scope.ctx());
        }
    } else {
        state.cancel_rectangle_scan();
    }
    state.marquee.kind(marquee_kind(tool)).operation(bar).constraint(constraint);
    state.lasso.operation(bar);
    state.polygon.operation(bar);
    state.magnetic.operation(bar);
    state.wand.drag.operation(bar);
    Box::new(SelectionPass { scope, state: RefCell::new(state), probe, which: which(tool), bar, canvas })
}

/// The pass's tool: the chosen framework tool built over this pass's probe in each call (the probe lives here, the
/// pass borrows it). A press without Cmd first drops a floating piece (#11368).
struct SelectionPass<'a> {
    scope: &'a ToolScope<'a>,
    state: RefCell<&'a mut SelectionTools>,
    probe: PcSelection,
    which: Which,
    bar: SelectionOperation,
    canvas: Option<(DocId, Option<u64>)>,
}

impl SelectionPass<'_> {
    /// Runs `f` on the chosen tool as a pass over this pass's probe.
    fn with<R>(&self, f: impl FnOnce(&mut dyn CanvasTool) -> R) -> R {
        let mut guard = self.state.borrow_mut();
        let s: &mut SelectionTools = &mut guard;
        match self.which {
            Which::Marquee => f(&mut s.marquee.pass(&self.probe)),
            // Other canvases still have the idle tool's cursor, but must not paint or advance the open outline.
            Which::Lasso | Which::Polygon | Which::Magnetic if s.outline_canvas.is_some() && s.outline_canvas != self.canvas => match self.which {
                Which::Lasso => {
                    let mut idle = LassoTool::new();
                    idle.operation(self.bar);
                    f(&mut idle.pass(&self.probe))
                }
                Which::Polygon => {
                    let mut idle = PolygonLassoTool::new();
                    idle.operation(self.bar);
                    f(&mut idle.pass(&self.probe))
                }
                _ => {
                    let mut idle = MagneticLassoTool::new(PcEdges::default());
                    *idle.settings_mut() = *s.magnetic.settings();
                    idle.operation(self.bar);
                    f(&mut idle.pass(&self.probe))
                }
            },
            Which::Lasso => f(&mut s.lasso.pass(&self.probe)),
            Which::Polygon => f(&mut s.polygon.pass(&self.probe)),
            Which::Magnetic => f(&mut s.magnetic.pass(&self.probe)),
            Which::Wand => f(&mut WandPass { state: &mut s.wand, probe: &self.probe, bar: self.bar, refused: self.refused_wand() }),
        }
    }
}

/// The measured click concerns an already selected complete row/column, not a line merely
/// crossing another selection. Check only that line once at the press, stopping at its first gap.
/// The mask is read without the 100% zoom hit-test shift (#18123), which would read the line before
/// this one: the first row/column of a hard rectangle counts as selected here.
fn selected_line(probe: &PcSelection, kind: MarqueeKind, at: Point) -> bool {
    let size = probe.size();
    let Some(sel) = probe.selection.as_ref() else { return false };
    if !at.x.is_finite() || !at.y.is_finite() || at.x < 0.0 || at.y < 0.0 || at.x >= f64::from(size.width) || at.y >= f64::from(size.height) {
        return false;
    }
    match kind {
        MarqueeKind::SingleRow => (0..size.width).all(|x| covers(sel, Point::new(f64::from(x) + 0.5, at.y), 0)),
        MarqueeKind::SingleColumn => (0..size.height).all(|y| covers(sel, Point::new(at.x, f64::from(y) + 0.5), 0)),
        _ => false,
    }
}

/// Forgets the press once the pointer has gone further than the click slop from it, so a drag that
/// comes back to its start is still a drag.
fn leave_click_slop(press: &mut Option<egui::Pos2>, pointer: &ToolPointer, cx: &ToolContext<'_>) {
    if press.is_some_and(|at| at.distance(pointer.pos) > cx.slop) {
        *press = None;
    }
}

impl SelectionPass<'_> {
    /// Is a click of this tool one the document refuses, which leaves a floating piece as it is (#27202)?
    fn refused_wand(&self) -> bool {
        self.which == Which::Wand && self.scope.with_app(|app| photocraft_engine::selection_cmds::wand_refuses_bitmap(&app.session))
    }
}

impl CanvasTool for SelectionPass<'_> {
    fn each_pass(&mut self, cx: &mut ToolContext<'_>) {
        self.with(|t| t.each_pass(cx));
    }

    /// A press that does not drag the piece's pixels drops a floating piece where it is first; the probe is then
    /// taken again, so the tool sees the document without the piece. A Magic Wand click the document refuses keeps it.
    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        let kind = self.state.borrow().marquee.marquee_kind();
        self.state.borrow_mut().line_click_deselect = self.which == Which::Marquee
            && self.bar == SelectionOperation::New
            && pointer.button == PointerButton::Primary
            && pointer.mods == Mods::NONE
            && !self.probe.floating()
            && cx.space().is_some_and(|space| selected_line(&self.probe, kind, space.view.to_doc(pointer.pos)));
        self.state.borrow_mut().line_press = Some(pointer.pos);
        if pointer.button == PointerButton::Primary
            && self.probe.floating()
            && let Some(at) = cx.space().map(|space| space.view.to_doc(pointer.pos))
            && let drag = drag_kind(&self.probe, at, pointer.mods, self.bar, PressRule::Drags)
            && !matches!(drag, Some(DragKind::Pixels { .. }))
            && !(!pointer.mods.cmd && self.refused_wand())
        {
            self.probe = self.scope.with_app(|app| {
                run(app, "select.drop", json!({}));
                PcSelection::of(app)
            });
        }
        if matches!(self.which, Which::Lasso | Which::Polygon | Which::Magnetic) && pointer.button == PointerButton::Primary {
            let mut state = self.state.borrow_mut();
            if state.outline_canvas != self.canvas {
                state.lasso.reset();
                state.polygon.reset();
                state.magnetic.reset();
                state.outline_canvas = self.canvas;
                // The pass before this press used an idle tool in this canvas.
                drop(state);
                self.with(|t| t.each_pass(cx));
            }
        }
        self.with(|t| t.press(pointer, cx))
    }

    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        leave_click_slop(&mut self.state.borrow_mut().line_press, pointer, cx);
        self.with(|t| t.drag(pointer, cx));
    }

    fn release(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        {
            let mut state = self.state.borrow_mut();
            state.line_click_deselect &= pointer.mods == Mods::NONE;
            leave_click_slop(&mut state.line_press, pointer, cx);
        }
        self.with(|t| t.release(pointer, cx));
    }

    fn hover(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.with(|t| t.hover(pointer, cx));
    }

    fn cancel(&mut self, reason: CancelReason, cx: &mut ToolContext<'_>) {
        {
            let mut state = self.state.borrow_mut();
            state.line_click_deselect = false;
            state.line_press = None;
        }
        self.with(|t| t.cancel(reason, cx));
    }

    fn claims(&self) -> ToolClaims {
        self.with(|t| t.claims())
    }

    fn key(&mut self, key: &ToolKey, cx: &mut ToolContext<'_>) -> bool {
        self.with(|t| t.key(key, cx))
    }

    fn paint(&self, draw: &Draw<'_>, cx: &ToolContext<'_>) {
        self.with(|t| t.paint(draw, cx));
    }

    /// The Magic Wand's cursor asks its marquee over the selection, which needs the state mutably.
    fn cursor(&self, cx: &ToolContext<'_>) -> Cursor {
        if self.which == Which::Wand {
            let mut guard = self.state.borrow_mut();
            let refused = self.refused_wand();
            return WandPass { state: &mut guard.wand, probe: &self.probe, bar: self.bar, refused }.wand_cursor(cx);
        }
        move_selection_cursor(self.with(|t| t.cursor(cx)))
    }

    fn takes(&self, button: PointerButton, mods: Mods) -> bool {
        self.with(|t| t.takes(button, mods))
    }

    fn autoscrolls(&self) -> bool {
        self.with(|t| t.autoscrolls())
    }

    /// The Magnetic Lasso traces with no button down, so while its outline is open a hover near the canvas edge scrolls
    /// toward it, as the Polygonal Lasso's does (#17239). craft-libs' Magnetic Lasso does not ask for it yet; this goes
    /// once it does.
    fn autoscrolls_on_hover(&self) -> bool {
        let magnetic_open = self.which == Which::Magnetic && matches!(self.state.borrow().magnetic.phase(), SelectPhase::Outline { .. });
        magnetic_open || self.with(|t| t.autoscrolls_on_hover())
    }

    fn view_only(&self) -> bool {
        self.with(|t| t.view_only())
    }

    /// While a line press may still deselect as a click, every move counts: a drag past the click
    /// slop and back within one host pass must not read as a click.
    fn takes_every_move(&self) -> bool {
        {
            let state = self.state.borrow();
            if state.line_click_deselect && state.line_press.is_some() {
                return true;
            }
        }
        self.with(|t| t.takes_every_move())
    }

    fn access(&self, cx: &ToolContext<'_>) -> Option<ToolAccess> {
        self.with(|t| t.access(cx))
    }

    fn command_form(&self) -> ToolPath {
        self.with(|t| t.command_form())
    }
}

/// The Magic Wand for one pass. A press inside the selection that drags it (an outline in New mode, the pixels with
/// Cmd) goes to the wand's marquee; a Cmd press elsewhere is the Move stand-in's; any other press is a click.
struct WandPass<'a> {
    state: &'a mut WandState,
    probe: &'a PcSelection,
    bar: SelectionOperation,
    /// Does the document refuse the wand's click (a Bitmap document)? A plain press on a floating piece then keeps the piece.
    refused: bool,
}

impl WandPass<'_> {
    /// What the cursor says a press at `at` drags. A floating piece is dragged only with Cmd: a plain press there samples (the piece
    /// is dropped first), unless the document refuses the wand: the piece then stays and the press drags the outline, as
    /// `press` decides.
    fn drag_kind(&self, pointer: &ToolPointer, at: Point) -> Option<DragKind> {
        if self.probe.floating() && !pointer.mods.cmd && !self.refused {
            return None;
        }
        drag_kind(self.probe, at, pointer.mods, self.bar, PressRule::Drags)
    }

    /// The Magic Wand's cursor (#16817). Over a selection a press would drag, and while that drag runs, it is the
    /// marquee's move cursor, the one every selection tool shows there (#12572). Otherwise it is the toolbar's wand with
    /// the hotspot at its tip, badged "+", "−" or "×" for Shift, Alt or both when there is a selection to combine with;
    /// Precise Other Cursors or Caps Lock give the crosshair. The options bar's mode alone adds no badge: that case was
    /// not measured and keeps its unbadged cursor.
    fn wand_cursor(&mut self, cx: &ToolContext<'_>) -> Cursor {
        let over = cx.pointer.as_ref().is_some_and(|pointer| cx.space().is_some_and(|space| self.drag_kind(pointer, space.view.to_doc(pointer.pos)).is_some()));
        if self.state.drag.active() || over {
            return self.state.drag.cursor(self.probe, cx);
        }
        if cx.precise() {
            return Cursor::Painted(PaintedCursor::Crosshair);
        }
        let badge = if self.probe.has_selection() { SelectionOperation::resolve(SelectionOperation::New, cx.mods, true).badge() } else { None };
        Cursor::Painted(PaintedCursor::tool(crate::icons::tool_icon(Tool::MagicWand), WAND_HOTSPOT, badge))
    }
}

/// The Magic Wand icon's point that sits on the pointer, in its 24-unit box: the wand's tip, at the upper right of the
/// default set's `wand_sparkles` glyph.
pub(crate) const WAND_HOTSPOT: egui::Vec2 = egui::vec2(20.5, 3.5);

impl CanvasTool for WandPass<'_> {
    fn each_pass(&mut self, cx: &mut ToolContext<'_>) {
        self.state.drag.each_pass(self.probe, cx);
    }

    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        let Some(at) = cx.space().map(|space| space.view.to_doc(pointer.pos)) else { return ToolAction::Ignored };
        // A piece still floats here where the document refuses the click: a press on it can become the outline's drag, which
        // drops the piece at its first move (`drop_piece_under_outline`); a click is refused at its release.
        if drag_kind(self.probe, at, pointer.mods, self.bar, PressRule::Drags).is_some() {
            return self.state.drag.press(self.probe, pointer, cx);
        }
        if pointer.mods.cmd {
            return ToolAction::Ignored;
        }
        let operation = SelectionOperation::resolve(self.bar, pointer.mods, self.probe.has_selection());
        self.state.clicks.push(WandClick { at, operation });
        ToolAction::Done
    }

    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.state.drag.drag(self.probe, pointer, cx);
    }

    fn release(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.state.drag.release(self.probe, pointer, cx);
    }

    fn cancel(&mut self, reason: CancelReason, cx: &mut ToolContext<'_>) {
        self.state.drag.cancel(self.probe, reason, cx);
    }

    fn paint(&self, _draw: &Draw<'_>, _cx: &ToolContext<'_>) {}

    /// The marquee's selection drag takes every move from the press, as the marquee's own does.
    fn takes_every_move(&self) -> bool {
        self.state.drag.active()
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Freehand("the Magic Wand command takes the same point")
    }
}

/// Runs an engine command; an error goes to the status line.
fn run(app: &mut PhotocraftApp, command: &str, params: Value) -> bool {
    match app.run(command, params) {
        Ok(_) => true,
        Err(e) => {
            app.ui.status = e;
            app.ui.status_error = true;
            false
        }
    }
}

pub(crate) fn deselect(app: &mut PhotocraftApp) {
    if app.session.is_enabled("select.deselect") {
        run(app, "select.deselect", json!({}));
    }
}

fn piece_offset(app: &PhotocraftApp) -> Option<(i32, i32)> {
    app.session.active().and_then(photocraft_engine::float_cmds::floating).map(|f| f.offset)
}

/// A Fixed Size box moved inside the `width` x `height` canvas at full size, as the reference application places one
/// clicked or released near the edge (#18143); on an axis where it is larger than the canvas it covers the canvas.
/// The origin and size are rounded to whole pixels first, so the fitted box is the one the engine selects: rounding
/// after the fit could push a fractional box's far edge a pixel past the canvas.
fn inside_canvas(rect: Rect, width: u32, height: u32) -> Rect {
    let fit = |lo: f64, hi: f64, size: f64| {
        let (lo, hi) = (lo.round(), lo.round() + (hi - lo).round());
        if hi - lo >= size {
            (0.0, size)
        } else if lo < 0.0 {
            (0.0, hi - lo)
        } else if hi > size {
            (size - (hi - lo), size)
        } else {
            (lo, hi)
        }
    };
    let (x0, x1) = fit(rect.x0, rect.x1, f64::from(width));
    let (y0, y1) = fit(rect.y0, rect.y1, f64::from(height));
    Rect::new(x0, y0, x1, y1)
}

/// The engine command of a selection a tool made: the one `SelectEvent::Commit` mapping. `tool` names the History
/// step (Single Row, Polygonal Lasso, Patch Tool) and picks the options the bar has for it.
pub(crate) fn run_commit(app: &mut PhotocraftApp, tool: Tool, shape: SelectionShape, op: SelectionOperation) {
    // With nothing selected, a marquee in Subtract mode starts a new selection (#33059), and so does a
    // single-line marquee in Intersect mode (#18176); a box in Intersect mode (not measured) selects nothing.
    let starts_new = match op {
        SelectionOperation::Subtract => matches!(tool, Tool::RectMarquee | Tool::EllipseMarquee | Tool::SingleRowMarquee | Tool::SingleColumnMarquee),
        SelectionOperation::Intersect => matches!(tool, Tool::SingleRowMarquee | Tool::SingleColumnMarquee),
        _ => false,
    };
    let op = if starts_new && app.session.active().is_some_and(|state| state.doc.selection.is_none()) { SelectionOperation::New } else { op };
    let mode = crate::tool_feedback::mode_name(op);
    let (anti_alias, feather) = (app.ui.tool_options.selection_anti_alias(tool), app.ui.tool_options.feather(tool));
    let r = |v: f64| v.round() as i64;
    match shape {
        SelectionShape::Rectangle(rect) | SelectionShape::Ellipse(rect) => {
            let rect = if tool == Tool::RectMarquee && app.ui.tool_options.rect_marquee.style == "fixedSize" {
                app.session.active().map_or(rect, |st| inside_canvas(rect, st.doc.size.width, st.doc.size.height))
            } else {
                rect
            };
            let ellipse = tool == Tool::EllipseMarquee;
            let mut params = json!({"x": r(rect.x0), "y": r(rect.y0), "width": r(rect.x1 - rect.x0), "height": r(rect.y1 - rect.y0), "mode": mode, "ellipse": ellipse, "antiAlias": anti_alias, "feather": feather});
            // `line` names the History step after the tool; a line has no anti-aliasing.
            match tool {
                Tool::SingleRowMarquee => (params["line"], params["antiAlias"]) = (json!("row"), json!(false)),
                Tool::SingleColumnMarquee => (params["line"], params["antiAlias"]) = (json!("column"), json!(false)),
                _ => {}
            }
            // A gesture that leaves nothing of a selection warns: a Rectangular Marquee intersect (#18125) and a
            // single-line marquee subtract or intersect (#33061). With no selection before it, it stays quiet.
            let no_pixels_pref = match (tool, op) {
                (Tool::RectMarquee, SelectionOperation::Intersect) => Some(RECT_MARQUEE_NO_PIXELS_PREF),
                (Tool::SingleRowMarquee | Tool::SingleColumnMarquee, SelectionOperation::Subtract | SelectionOperation::Intersect) => {
                    Some(LINE_MARQUEE_NO_PIXELS_PREF)
                }
                _ => None,
            }
            .filter(|_| app.session.active().is_some_and(|state| state.doc.selection.is_some()));
            match app.run("select.rect", params) {
                Ok(reply) if ellipse && reply.get("noPixels").and_then(Value::as_bool) == Some(true) => {
                    // Only a completed tool gesture warns. The engine keeps its one History state;
                    // scripted select.rect calls remain non-modal.
                    let _ = crate::dialogs::alerts::alert_once(app, tl!("No pixels are selected."), "ellipseMarquee.noPixelsSelected");
                }
                Ok(reply)
                    if let Some(pref) = no_pixels_pref
                        && reply.get("noPixels").and_then(Value::as_bool) == Some(true) =>
                {
                    let _ = crate::dialogs::alerts::alert_once(app, tl!("No pixels are selected."), pref);
                }
                Ok(reply) if reply.get("noPixelsAbove50Percent").and_then(Value::as_bool) == Some(true) => {
                    // The engine checks the final combined mask once, for an ellipse (#18107) and a
                    // single row or column (#33069) only; the warning keeps both
                    // that selection and its already committed History state.
                    crate::dialogs::alerts::alert(app, tl!("No pixels are more than 50% selected. The selection edges will not be visible."));
                }
                Err(error) => {
                    app.ui.status = error;
                    app.ui.status_error = true;
                }
                _ => {}
            }
        }
        SelectionShape::Polygon(points) => {
            // Enter or a double-click on two Polygonal Lasso points closes a line that selects nothing (#18113): New
            // records the step with no selection and warns, Add records it and keeps the selection, as the reference
            // does. Subtract and Intersect (not measured) commit nothing, as before.
            let line = tool == Tool::PolygonLasso && points.len() == 2;
            if line && !matches!(op, SelectionOperation::New | SelectionOperation::Add) {
                return;
            }
            let points: Vec<[f64; 2]> = points.iter().map(|p| [p.x, p.y]).collect();
            let mut params = json!({"points": points, "mode": mode, "antiAlias": anti_alias, "feather": feather});
            if tool == Tool::PolygonLasso {
                params["polygonal"] = json!(true);
            }
            // The Lasso adds only what lies on the canvas (#34074). Without a feather, its Subtract and Intersect
            // still reach a selection's part past the canvas, and the Polygonal Lasso keeps the rest too (#18117).
            if tool == Tool::Lasso && matches!(op, SelectionOperation::New | SelectionOperation::Add) {
                params["clipToCanvas"] = json!(true);
            }
            let tool_step = match tool {
                Tool::Patch => Some("Patch Tool"),
                Tool::ContentAwareMove => Some("Content-Aware Move Tool"),
                _ => None,
            };
            if let Some(name) = tool_step {
                params["historyName"] = json!(name);
            }
            // A Lasso drag that leaves nothing selected warns too (#34060). A Subtract or Intersect drag with nothing
            // selected before it stays quiet, as with the marquees.
            let selected = |app: &PhotocraftApp| app.session.active().is_some_and(|state| state.doc.selection.is_some());
            let no_pixels_pref = match tool {
                Tool::PolygonLasso if line && op == SelectionOperation::New => Some(POLYGON_LASSO_NO_PIXELS_PREF),
                Tool::Lasso if selected(app) || !matches!(op, SelectionOperation::Subtract | SelectionOperation::Intersect) => Some(LASSO_NO_PIXELS_PREF),
                _ => None,
            };
            match app.run("select.lasso", params) {
                Ok(_)
                    if let Some(pref) = no_pixels_pref
                        && !selected(app) =>
                {
                    let _ = crate::dialogs::alerts::alert_once(app, tl!("No pixels are selected."), pref);
                }
                // Only the Lasso's own drag warns of a selection too weak to show its edges (#34064); the other
                // tools that draw with this command were not measured.
                Ok(reply) if tool == Tool::Lasso && reply.get("noPixelsAbove50Percent").and_then(Value::as_bool) == Some(true) => {
                    crate::dialogs::alerts::alert(app, tl!("No pixels are more than 50% selected. The selection edges will not be visible."));
                }
                Err(error) => {
                    app.ui.status = error;
                    app.ui.status_error = true;
                }
                _ => {}
            }
        }
        // `SelectionShape` is `#[non_exhaustive]`: a shape the app has no engine command for commits nothing.
        _ => {}
    }
}

#[cfg(test)]
#[path = "../../marquee_half_selected_warning_tests.rs"]
mod marquee_half_selected_warning_tests;

#[cfg(test)]
#[path = "../../marquee_no_pixels_warning_tests.rs"]
mod marquee_no_pixels_warning_tests;

#[cfg(test)]
#[path = "../../marquee_intersect_empty_alert_tests.rs"]
mod marquee_intersect_empty_alert_tests;

/// The "Don't show again" key of the Rectangular Marquee's "No pixels are selected." alert (#18125).
pub(crate) const RECT_MARQUEE_NO_PIXELS_PREF: &str = "rectMarquee.noPixelsSelected";

/// The "Don't show again" key of the Single Row and Single Column Marquee's "No pixels are selected." alert (#33061).
pub(crate) const LINE_MARQUEE_NO_PIXELS_PREF: &str = "lineMarquee.noPixelsSelected";

/// The "Don't show again" key of the Polygonal Lasso's "No pixels are selected." alert (#18113).
pub(crate) const POLYGON_LASSO_NO_PIXELS_PREF: &str = "polygonLasso.noPixelsSelected";

/// The "Don't show again" key of the Lasso's "No pixels are selected." alert (#34060).
pub(crate) const LASSO_NO_PIXELS_PREF: &str = "lasso.noPixelsSelected";

#[cfg(test)]
#[path = "../../polygon_lasso_two_point_close_tests.rs"]
mod polygon_lasso_two_point_close_tests;

#[cfg(test)]
#[path = "../../polygon_lasso_click_inside_selection_tests.rs"]
mod polygon_lasso_click_inside_selection_tests;

#[cfg(test)]
#[path = "lasso_past_canvas_tests.rs"]
mod lasso_past_canvas_tests;

#[cfg(test)]
#[path = "lasso_backspace_drag_tests.rs"]
mod lasso_backspace_drag_tests;

/// Turns what the selection tools reported during the run into engine commands, in order. Each tool's events are
/// taken once, so a second pass in the same frame finds nothing left to run.
pub(crate) fn drain(app: &mut PhotocraftApp, state: &mut SelectionTools, _response: &ToolHostResponse) {
    let marquee = marquee_tool(state.marquee.marquee_kind());
    let mut events = state.marquee.take_events().into_iter().peekable();
    while let Some(event) = events.next() {
        // The pinned line marquee reports a press on the selection released without moving a
        // whole pixel as a dismissed outline drag, then a line Commit: for a click, and also for a
        // drag that came back to its start. Consume the pair; a click (the pointer never left the
        // click slop) deselects, a drag away and back leaves the selection as it was.
        if state.line_click_deselect
            && matches!(&event, SelectEvent::DragSelection(EditEvent::Cancel { reason: CancelReason::Dismissed, .. }))
            && matches!(events.peek(), Some(SelectEvent::Commit { shape: SelectionShape::Rectangle(_), operation: SelectionOperation::New, .. }))
        {
            apply(app, &mut state.lock_prompted, marquee, event);
            if let Some(commit) = events.next()
                && state.line_press.is_some()
            {
                deselect_or_apply(app, &mut state.lock_prompted, marquee, state.marquee.marquee_kind(), commit);
            }
            state.line_click_deselect = false;
            state.line_press = None;
            continue;
        }
        // At 100% zoom a hard rectangle's hit test is shifted one pixel (#18123), so the marquee misses
        // its first row/column and reports a click there as a plain line Commit with no
        // dismissed drag before it. A click still deselects; a drag commits its line as before.
        if state.line_click_deselect && matches!(&event, SelectEvent::Commit { shape: SelectionShape::Rectangle(_), operation: SelectionOperation::New, .. }) {
            if state.line_press.is_some() {
                deselect_or_apply(app, &mut state.lock_prompted, marquee, state.marquee.marquee_kind(), event);
            } else {
                apply(app, &mut state.lock_prompted, marquee, event);
            }
            state.line_click_deselect = false;
            state.line_press = None;
            continue;
        }
        apply(app, &mut state.lock_prompted, marquee, event);
    }
    for event in state.lasso.take_events() {
        apply(app, &mut state.lock_prompted, Tool::Lasso, event);
    }
    for event in state.polygon.take_events() {
        apply(app, &mut state.lock_prompted, Tool::PolygonLasso, event);
    }
    for event in state.magnetic.take_events() {
        apply(app, &mut state.lock_prompted, Tool::MagneticLasso, event);
    }
    state.wand.drag.drain(app, Tool::MagicWand);
    for click in std::mem::take(&mut state.wand.clicks) {
        wand_click(app, &click);
    }
    // PLAN: assumed `magnetic_lasso_ui::store(app: &mut PhotocraftApp, tool: &MagneticLassoTool<PcEdges>)` (tools-w64).
    magnetic_lasso_ui::store(app, &state.magnetic);
}

/// A click's line Commit deselects when it lands on the selected line. A click that snapped to
/// another line, say a guide's, selects that line as the commit says.
fn deselect_or_apply(app: &mut PhotocraftApp, prompted: &mut bool, tool: Tool, kind: MarqueeKind, commit: SelectEvent) {
    let on_selected = match &commit {
        SelectEvent::Commit { shape: SelectionShape::Rectangle(rect), .. } => selected_line(&PcSelection::of(app), kind, rect.center()),
        _ => false,
    };
    if on_selected {
        deselect(app);
    } else {
        apply(app, prompted, tool, commit);
    }
}

#[cfg(test)]
#[path = "../../single_line_marquee_click_deselect_tests.rs"]
mod single_line_marquee_click_deselect_tests;

#[cfg(test)]
#[path = "marquee_fixed_size_edge_tests.rs"]
mod marquee_fixed_size_edge_tests;

#[cfg(test)]
#[path = "marquee_fixed_ratio_edge_tests.rs"]
mod marquee_fixed_ratio_edge_tests;

fn apply(app: &mut PhotocraftApp, prompted: &mut bool, tool: Tool, event: SelectEvent) {
    match event {
        SelectEvent::Commit { shape, operation, .. } => match (tool, shape) {
            // PLAN: assumed `magnetic_lasso_ui::commit(app, points: &[Point], mode: &str)` (tools-w64).
            (Tool::MagneticLasso, SelectionShape::Polygon(points)) => magnetic_lasso_ui::commit(app, &points, crate::tool_feedback::mode_name(operation)),
            (_, shape) => run_commit(app, tool, shape, operation),
        },
        SelectEvent::Deselect => deselect(app),
        SelectEvent::DragSelection(edit) => drag_event(app, prompted, tool, edit),
        _ => {}
    }
}

/// A Bitmap document refuses every Magic Wand click, also one beside the canvas or inside the selection, which would
/// deselect: shows the alert and says whether it did (#27202).
fn wand_bitmap_alert(app: &mut PhotocraftApp) -> bool {
    let refused = photocraft_engine::selection_cmds::wand_refuses_bitmap(&app.session);
    if refused {
        let _ = crate::dialogs::alerts::alert(app, tl!(photocraft_engine::selection_cmds::WAND_BITMAP_ERROR));
    }
    refused
}

/// A Magic Wand click: a New click off the document deselects ("Deselect", #11782), any other samples. With nothing
/// selected that click records its "Deselect" step too (#12572); the Deselect command is unavailable then, so the wand's
/// own command does it, at a point no document has.
fn wand_click(app: &mut PhotocraftApp, click: &WandClick) {
    if wand_bitmap_alert(app) {
        return;
    }
    let (x, y) = (click.at.x.floor(), click.at.y.floor());
    let on_canvas = app.session.active().is_some_and(|st| st.doc.bounds().contains(x as i32, y as i32));
    if click.operation == SelectionOperation::New && !on_canvas {
        if app.session.is_enabled("select.deselect") {
            deselect(app);
        } else if app.session.active().is_some() {
            run(app, "select.magicWand", json!({"x": -1, "y": -1, "mode": "replace"}));
        }
        return;
    }
    let o = app.ui.tool_options.clone();
    // With nothing selected, a Subtract or Intersect click makes a new selection, as the reference's does (measured).
    let selected = app.session.active().and_then(|st| st.doc.selection.as_ref()).is_some_and(|s| !s.content_bounds().is_empty());
    let operation = match click.operation {
        SelectionOperation::Subtract | SelectionOperation::Intersect if !selected => SelectionOperation::New,
        op => op,
    };
    let mode = crate::tool_feedback::mode_name(operation);
    let params = json!({"x": x, "y": y, "tolerance": o.magic_wand_tolerance, "contiguous": o.magic_wand_contiguous, "antiAlias": o.magic_wand_anti_alias, "sampleAllLayers": o.sample_all.magic_wand, "sampleSize": o.magic_wand_sample_size, "mode": mode});
    match app.run("select.magicWand", params) {
        // A click that leaves nothing selected says so, as the reference does (#11781); the command itself only reports it.
        Ok(r) if r["selected"] == json!(false) => {
            let _ = crate::dialogs::alerts::warning_once(app, tl!("No pixels are selected."), WAND_NO_PIXELS_PREF);
        }
        Ok(_) => {}
        Err(e) if e == photocraft_engine::selection_cmds::WAND_GROUP_TARGET_ERROR => {
            // The reference answers a group target with Sample All Layers off with an alert and an OK
            // button, not the status line (#11784). The engine ran nothing, so the selection and the
            // History are already as they were.
            let _ = crate::dialogs::alerts::alert(app, tl!(photocraft_engine::selection_cmds::WAND_GROUP_TARGET_ERROR));
        }
        // Every other answer, and every other tool's error, stays on the status line (`run`).
        Err(e) => crate::dialogs::alerts::report_error(app, e),
    }
}

/// The "Don't show again" key of the Magic Wand's "No pixels are selected." alert.
pub(crate) const WAND_NO_PIXELS_PREF: &str = "magicWand.noPixelsSelected";

fn drag_event(app: &mut PhotocraftApp, prompted: &mut bool, tool: Tool, edit: EditEvent<SelectionDrag>) {
    match edit {
        EditEvent::Begin { before: Mixed::Same(drag), .. } => {
            *prompted = false;
            begin_drag(app, drag.kind);
        }
        EditEvent::Update { value, .. } => {
            drop_piece_under_outline(app, value);
            refuse_pixel_drag(app, prompted, value);
        }
        EditEvent::Commit { after, .. } => {
            *prompted = false;
            finish_drag(app, tool, after);
        }
        EditEvent::Cancel { .. } => {
            *prompted = false;
            if crate::move_ui::discard_stale_float_drag(app) {
                return;
            }
            crate::move_ui::cancel_channel_drag(app);
            // A cut that never moved goes back, so Undo isn't spent on it.
            if piece_offset(app) == Some((0, 0)) {
                run(app, "select.drop", json!({}));
            }
        }
        _ => {}
    }
}

/// The press of a pixel drag cuts the selected pixels into a floating piece (Cmd+Alt: a copy, leaving a piece
/// already there where it is). A layer that cannot float refuses at the drag's first move instead (`refuse_pixel_drag`).
fn begin_drag(app: &mut PhotocraftApp, kind: DragKind) {
    let DragKind::Pixels { copy, .. } = kind else { return };
    if crate::move_ui::begin_channel_drag(app, copy) {
        return;
    }
    if piece_offset(app).is_some() {
        crate::move_ui::begin_existing_float_drag(app, copy);
        return;
    }
    // PLAN: assumed `move_lock::pixels_locked(app: &PhotocraftApp) -> bool` (tools-w65).
    if crate::move_lock::pixels_locked(app) {
        return;
    }
    let mut params = json!({"dx": 0, "dy": 0, "copy": copy});
    // The floating piece captures its history label when the press creates it.
    if copy {
        params["stepName"] = json!("Duplicate");
    }
    if let Err(e) = app.run("select.float", params) {
        crate::move_ui::report_float_error(app, e);
    }
}

/// An outline's drag that started on a floating piece drops the piece before the outline moves: only a Magic Wand press
/// in a Bitmap document leaves it floating until then, as a click there is refused (#27202).
fn drop_piece_under_outline(app: &mut PhotocraftApp, drag: SelectionDrag) {
    if matches!(drag.kind, DragKind::Outline) && drag.delta != [0, 0] && piece_offset(app).is_some() {
        run(app, "select.drop", json!({}));
    }
}

/// The lock message of a pixel drag that could not cut: shown at the first move, never for a click.
fn refuse_pixel_drag(app: &mut PhotocraftApp, prompted: &mut bool, drag: SelectionDrag) {
    let pixels = matches!(drag.kind, DragKind::Pixels { .. });
    if pixels && drag.delta != [0, 0] && !*prompted && piece_offset(app).is_none() && crate::move_lock::pixels_locked(app) {
        crate::move_lock::prompt(app);
        *prompted = true;
    }
}

/// The release of a selection drag: the outline moves (`Move Selection`) or the piece does. A click deselects; a
/// click on a piece that never moved puts it back. A Magic Wand click in a Bitmap document is refused instead (#27202).
fn finish_drag(app: &mut PhotocraftApp, tool: Tool, drag: SelectionDrag) {
    let pixels = matches!(drag.kind, DragKind::Pixels { .. });
    let [dx, dy] = drag.delta;
    if pixels && crate::move_ui::discard_stale_float_drag(app) {
        return;
    }
    if pixels && app.channel_drag.is_some() {
        if crate::move_lock::pixels_locked(app) {
            crate::move_ui::cancel_channel_drag(app);
        } else {
            crate::move_ui::finish(app, f64::from(dx), f64::from(dy));
        }
        return;
    }
    let offset = piece_offset(app);
    match (pixels, dx == 0 && dy == 0) {
        (true, true) if offset == Some((0, 0)) => {
            run(app, "select.drop", json!({}));
        }
        (true, true) => {}
        (false, true) if tool == Tool::MagicWand && wand_bitmap_alert(app) => {}
        (false, true) => deselect(app),
        // The cut was refused: nothing floats and nothing moves.
        (true, false) if offset.is_none() => {}
        (true, false) => {
            run(app, "select.float", json!({"dx": dx, "dy": dy}));
        }
        (false, false) => {
            drop_piece_under_outline(app, drag);
            run(app, "select.transformSelection", json!({"dx": dx, "dy": dy, "stepName": "Move Selection"}));
        }
    }
}

/// The selection a floating piece on document `idx` shows its ants for, before its offset: the moved pixels' outline,
/// as in Photoshop (#7538); `None` outlines the document's selection. The surface's tiles are shared, so the clone is
/// cheap.
pub(crate) fn floating_outline(app: &PhotocraftApp, idx: usize) -> Option<photocraft_raster::Surface> {
    if app.session.active_index() != Some(idx) {
        return None;
    }
    let f = photocraft_engine::float_cmds::floating(app.session.active()?)?;
    // The overlay wraps the document selection at the accumulated offset during a drag.
    if f.wrapped_outline.is_some() { None } else { f.parts.outline().cloned() }
}

/// Where the selection is drawn relative to where it is: a floating piece's offset plus a drag in progress, else the
/// selection drag, else the offset of Move-tool layers that carry the selection along (#7538).
pub(crate) fn shown_offset(app: &PhotocraftApp) -> Option<(i32, i32)> {
    if crate::move_ui::channel_drag_stale(app) {
        return None;
    }
    crate::move_ui::floating_offset(app)
        // A channel drag previews the selected samples directly, without a floating layer piece.
        .or_else(|| app.channel_drag.as_ref().filter(|_| !crate::move_lock::pixels_locked(app)).and_then(|_| app.canvas_tools.selection.pixel_drag_offset()))
        .or_else(|| app.canvas_tools.selection.outline_drag_offset())
        .or_else(|| app.canvas_tools.retouch.drag_offset())
        .or_else(|| crate::move_ui::carries_selection(app).then(|| app.canvas_tools.mover.offset()).flatten())
}

#[cfg(test)]
#[path = "../../single_line_marquee_intersect_empty_tests.rs"]
mod single_line_marquee_intersect_empty_tests;

#[cfg(test)]
#[path = "selection_duplicate_history_tests.rs"]
mod selection_duplicate_history_tests;

#[cfg(test)]
#[path = "lasso_outline_drag_cursor_tests.rs"]
mod lasso_outline_drag_cursor_tests;

#[cfg(test)]
#[path = "selection_precise_intersect_badge_tests.rs"]
mod selection_precise_intersect_badge_tests;

#[cfg(test)]
#[path = "../magic_wand_cursor_tests.rs"]
mod magic_wand_cursor_tests;

#[cfg(test)]
#[path = "lasso_straight_segment_cursor_tests.rs"]
mod lasso_straight_segment_cursor_tests;

#[cfg(test)]
#[path = "move_selection_cursor_tests.rs"]
mod move_selection_cursor_tests;

#[cfg(test)]
#[path = "selection_ctrl_move_cursor_tests.rs"]
mod selection_ctrl_move_cursor_tests;

#[cfg(test)]
mod tests {
    use egui::Modifiers;

    use super::*;
    use crate::canvas::{ToolEvent, tool_event};

    /// One release of a selection tool and the engine command it runs.
    struct Row {
        name: &'static str,
        tool: Tool,
        /// The options bar's operation: 0 New, 1 Add, 2 Subtract, 3 Intersect.
        bar: u8,
        mods: Modifiers,
        /// A rectangle selected first: x, y, width, height.
        existing: Option<[i32; 4]>,
        path: &'static [[f64; 2]],
        /// Each point is a click (the Polygonal Lasso) instead of a press, moves and a release.
        clicks: bool,
        command: &'static str,
        /// Parameters the command must carry.
        expect: fn() -> Value,
        /// Parameters it must not carry.
        absent: &'static [&'static str],
        step: Option<&'static str>,
    }

    const SQUARE: [i32; 4] = [10, 10, 20, 20];
    const FAR: [i32; 4] = [100, 100, 10, 10];

    fn rows() -> Vec<Row> {
        let row = |name, tool, command, path: &'static [[f64; 2]], expect: fn() -> Value| Row {
            name,
            tool,
            bar: 0,
            mods: Modifiers::NONE,
            existing: None,
            path,
            clicks: false,
            command,
            expect,
            absent: &[],
            step: None,
        };
        vec![
            row(
                "rectangle, New",
                Tool::RectMarquee,
                "select.rect",
                &[[20.0, 20.0], [60.0, 50.0]],
                || json!({"x": 20, "y": 20, "width": 40, "height": 30, "mode": "replace", "ellipse": false, "antiAlias": true, "feather": 3}),
            ),
            Row {
                mods: Modifiers::SHIFT,
                existing: Some(FAR),
                ..row(
                    "ellipse, Shift at the press adds",
                    Tool::EllipseMarquee,
                    "select.rect",
                    &[[20.0, 20.0], [60.0, 50.0]],
                    || json!({"mode": "add", "ellipse": true}),
                )
            },
            Row {
                bar: 2,
                existing: Some(FAR),
                ..row("the bar's Subtract", Tool::RectMarquee, "select.rect", &[[20.0, 20.0], [60.0, 50.0]], || json!({"mode": "subtract"}))
            },
            Row {
                step: Some("Single Row Marquee"),
                ..row(
                    "single row",
                    Tool::SingleRowMarquee,
                    "select.rect",
                    &[[120.3, 37.6]],
                    || json!({"x": 0, "y": 37, "width": 400, "height": 1, "mode": "replace", "line": "row", "antiAlias": false}),
                )
            },
            Row {
                mods: Modifiers::SHIFT,
                existing: Some(FAR),
                ..row(
                    "single column, Shift adds",
                    Tool::SingleColumnMarquee,
                    "select.rect",
                    &[[42.9, 80.0]],
                    || json!({"x": 42, "y": 0, "width": 1, "height": 300, "mode": "add", "line": "column", "antiAlias": false}),
                )
            },
            Row {
                absent: &["polygonal"],
                step: Some("Lasso"),
                ..row(
                    "freehand lasso, feather from the bar",
                    Tool::Lasso,
                    "select.lasso",
                    &[[40.0, 30.0], [160.0, 30.0], [160.0, 120.0], [40.0, 120.0]],
                    || json!({"mode": "replace", "antiAlias": true, "feather": 3}),
                )
            },
            Row {
                clicks: true,
                step: Some("Polygonal Lasso"),
                ..row(
                    "polygon closed on its start",
                    Tool::PolygonLasso,
                    "select.lasso",
                    &[[100.0, 100.0], [300.0, 100.0], [300.0, 200.0], [100.0, 100.0]],
                    || json!({"mode": "replace", "polygonal": true, "feather": 3}),
                )
            },
            Row {
                clicks: true,
                mods: Modifiers::SHIFT,
                existing: Some([350, 250, 20, 20]),
                ..row(
                    "polygon latches the mode at its first click",
                    Tool::PolygonLasso,
                    "select.lasso",
                    &[[100.0, 100.0], [300.0, 100.0], [300.0, 200.0], [100.0, 200.0], [100.0, 100.0]],
                    || json!({"mode": "add", "polygonal": true}),
                )
            },
            Row {
                existing: Some(SQUARE),
                step: Some("Deselect"),
                ..row("a click outside deselects", Tool::RectMarquee, "select.deselect", &[[200.0, 200.0]], || json!({}))
            },
            Row {
                existing: Some(SQUARE),
                step: Some("Deselect"),
                ..row("a click inside deselects (a drag of zero)", Tool::RectMarquee, "select.deselect", &[[20.0, 20.0]], || json!({}))
            },
            Row {
                existing: Some(SQUARE),
                step: Some("Move Selection"),
                ..row(
                    "a drag inside moves the outline",
                    Tool::RectMarquee,
                    "select.transformSelection",
                    &[[20.0, 20.0], [30.0, 25.0]],
                    || json!({"dx": 10, "dy": 5, "stepName": "Move Selection"}),
                )
            },
            Row {
                mods: Modifiers::COMMAND,
                existing: Some(SQUARE),
                ..row("Cmd drag inside floats the pixels", Tool::RectMarquee, "select.float", &[[20.0, 20.0], [35.0, 20.0]], || json!({"dx": 15, "dy": 0}))
            },
            Row {
                mods: Modifiers::COMMAND,
                existing: Some(SQUARE),
                ..row("a Cmd click inside drops the unmoved piece", Tool::RectMarquee, "select.drop", &[[20.0, 20.0]], || json!({}))
            },
            Row {
                step: Some("Magic Wand"),
                ..row("wand click", Tool::MagicWand, "select.magicWand", &[[50.0, 50.0]], || json!({"x": 50, "y": 50, "mode": "replace", "antiAlias": true}))
            },
            Row {
                existing: Some(SQUARE),
                ..row("wand click off the document in New deselects", Tool::MagicWand, "select.deselect", &[[-30.0, -30.0]], || json!({}))
            },
        ]
    }

    fn app() -> Box<PhotocraftApp> {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
        app.sync_views();
        app.ui.extras.snap = false;
        app.ui.view.show.smart_guides = false;
        app.ui.tool_options.anti_alias = true;
        for tool in Tool::ALL {
            app.ui.tool_options.set_feather(tool, 3.0);
        }
        app
    }

    #[test]
    fn marquee_hit_shift_respects_implicit_selection_bounds_and_extreme_points() {
        let mut app = app();
        app.run("view.actualPixels", json!({})).unwrap();
        app.run("select.rect", json!({"x": 20, "y": 20, "width": 20, "height": 20})).unwrap();
        let probe = PcSelection::classified_for_test(&app);
        assert!(probe.shifted);
        assert!(!probe.inside_selection(Point::new(20.0, 25.0)));
        assert!(probe.inside_selection(Point::new(21.0, 25.0)));
        assert!(!probe.inside_selection(Point::new(f64::from(i32::MIN), f64::from(i32::MIN))));

        app.session
            .edit("Implicit selection fixture", |doc, _| {
                doc.selection = Some(photocraft_raster::Surface::with_default(photocraft_color::PixelFormat::GRAY8, &[1.0]));
                Ok(())
            })
            .unwrap();
        let probe = PcSelection::classified_for_test(&app);
        assert!(probe.has_selection());
        assert!(!probe.shifted);
        assert!(probe.inside_selection(Point::new(0.0, 0.0)));
        assert!(!probe.inside_selection(Point::new(-1.0, 0.0)));
        assert!(!probe.inside_selection(Point::new(f64::from(probe.size.width), 0.0)));
    }

    fn same(actual: &Value, expected: &Value) -> bool {
        match (actual.as_f64(), expected.as_f64()) {
            (Some(a), Some(e)) => (a - e).abs() < 1e-9,
            _ => actual == expected,
        }
    }

    fn drive(app: &mut PhotocraftApp, row: &Row) {
        let m = row.mods;
        let down = |app: &mut PhotocraftApp, p: [f64; 2]| tool_event(app, ToolEvent::Down { x: p[0], y: p[1], pressure: 1.0 }, m);
        let up = |app: &mut PhotocraftApp, p: [f64; 2]| tool_event(app, ToolEvent::Up { x: p[0], y: p[1] }, m);
        if row.clicks {
            // Frames between the clicks pass egui's double-click delay, so no click pair is a double click.
            let delay = app.ctx().options(|o| o.input_options.max_double_click_delay);
            let frames = (delay * 60.0).ceil() as usize + 1;
            for &p in row.path {
                down(app, p);
                up(app, p);
                for _ in 0..frames {
                    crate::canvas::testing::frame(app);
                }
            }
            return;
        }
        down(app, row.path[0]);
        for &p in &row.path[1..] {
            tool_event(app, ToolEvent::Move { x: p[0], y: p[1], pressure: 1.0 }, m);
        }
        up(app, *row.path.last().unwrap());
    }

    /// Every release of a selection tool runs the engine command the options bar and the modifiers at the press name:
    /// shape, mode, line, polygonal, feather, and the History step.
    #[test]
    fn a_release_runs_its_selection_command() {
        for row in rows() {
            let mut app = app();
            app.ui.tool = row.tool;
            app.ui.set_selection_mode(row.bar);
            if let Some([x, y, width, height]) = row.existing {
                app.run("select.rect", json!({"x": x, "y": y, "width": width, "height": height})).unwrap();
            }
            drive(&mut app, &row);
            assert!(!app.ui.status_error, "{}: {}", row.name, app.ui.status);
            let (command, params) = app.session.journal.last().expect("a command ran").clone();
            assert_eq!(command, row.command, "{}", row.name);
            for (key, want) in (row.expect)().as_object().unwrap() {
                assert!(same(&params[key.as_str()], want), "{}: {key} is {} not {want}", row.name, params[key.as_str()]);
            }
            for key in row.absent {
                assert!(params.get(*key).is_none(), "{}: {key} is set", row.name);
            }
            if let Some(step) = row.step {
                let label = app.session.active().unwrap().history.undo_label().map(str::to_string);
                assert_eq!(label.as_deref(), Some(step), "{}", row.name);
            }
        }
    }

    /// A New wand click off the document deselects; in Add mode it does not.
    #[test]
    fn a_wand_click_off_the_document_keeps_the_selection_in_add_mode() {
        let mut app = app();
        app.ui.tool = Tool::MagicWand;
        app.ui.set_selection_mode(1);
        app.run("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
        tool_event(&mut app, ToolEvent::Down { x: -30.0, y: -30.0, pressure: 1.0 }, Modifiers::NONE);
        tool_event(&mut app, ToolEvent::Up { x: -30.0, y: -30.0 }, Modifiers::NONE);
        assert!(app.session.active().unwrap().doc.selection.is_some());
    }
}

#[cfg(test)]
#[path = "../marquee_type_layer_ctrl_cursor_tests.rs"]
mod marquee_type_layer_ctrl_cursor_tests;
#[cfg(test)]
#[path = "wand_group_dialog_tests.rs"]
mod wand_group_dialog_tests;

#[cfg(all(test, not(target_arch = "wasm32")))]
mod rectangle_runtime_tests {
    use super::*;
    use photocraft_color::{ColorMode, PixelFormat, SampleType};

    #[test]
    fn clearing_the_selection_cancels_the_pending_rectangle_scan() {
        use crate::canvas::{ToolEvent, tool_event};
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, mpsc};

        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
        app.run("select.rect", json!({"x": 20, "y": 20, "width": 300, "height": 200})).unwrap();
        app.run("view.actualPixels", json!({})).unwrap();
        app.sync_views();
        app.ui.tool = Tool::RectMarquee;
        let probe = PcSelection::of(&app);
        let selection = probe.selection.as_ref().unwrap();
        let key = (probe.document, selection.generation(), photocraft_raster::spill::read_error_generation());
        let (_pending, receiver) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        app.canvas_tools.selection.rectangle.running = Some(RunningRectangle { key, receiver, cancel: cancel.clone() });

        app.run("select.deselect", json!({})).unwrap();
        tool_event(&mut app, ToolEvent::Move { x: 25.0, y: 25.0, pressure: 1.0 }, egui::Modifiers::NONE);
        assert_eq!(app.current_zoom(), 1.0);
        assert_eq!(app.ui.tool, Tool::RectMarquee);
        assert!(cancel.load(Ordering::Relaxed), "clearing the mask cancels its obsolete scan");
    }

    #[test]
    fn failed_classification_is_cached_until_the_selection_changes() {
        let mut selection = photocraft_raster::Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
        let key = (17, selection.generation(), photocraft_raster::spill::read_error_generation());
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(Err(())).unwrap();
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut state = RectangleState { ready: None, running: Some(RunningRectangle { key, receiver: rx, cancel }) };
        let ctx = egui::Context::default();
        assert!(!state.poll(17, &selection, &ctx));
        assert_eq!(state.ready, Some((key, false)));
        assert!(!state.poll(17, &selection, &ctx));
        assert!(state.running.is_none(), "the same failure does not spawn another worker");
        selection.write_pixel(0, 0, &[1.0]);
        assert_ne!(selection.generation(), key.1);
    }
}
