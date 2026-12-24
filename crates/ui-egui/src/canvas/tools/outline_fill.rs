//! The Outline Fill tool (#13506): the Lasso's outline (a freehand drag, Alt-click straight segments, Enter closes,
//! Escape cancels, Backspace retracts), whose close fills the enclosed area on the target with `paint.outlineFill`
//! instead of selecting it. With Shape set to Rectangle or Ellipse, a marquee drag draws the outline instead.

use std::cell::RefCell;

use craft::behavior::kurbo::Point;
use craft::behavior::kurbo::Rect;
use craft::behavior::{CancelReason, Cursor, PaintedCursor, PixelSize, PointerButton, PointerGlyph};
use craft::imaging::ui::select::{LassoTool, MarqueeKind, MarqueeTool, SelectEvent, SelectPhase, SelectionProbe, SelectionShape};
use craft::keymap::Mods;
use craft::ui::canvas::{CanvasTool, ToolAccess, ToolAction, ToolClaims, ToolContext, ToolHostResponse, ToolKey, ToolPath, ToolPointer};
use craft::ui::primitives::Draw;
use photocraft_doc::DocId;
use serde_json::json;

use super::selection::PcSelection;
use super::{FamilyTool, ToolScope};
use crate::PhotocraftApp;
use crate::canvas::document_display::CanvasHost;
use crate::state::Tool;

/// The Outline Fill outline between passes.
#[derive(Default)]
pub(crate) struct OutlineFillState {
    lasso: LassoTool,
    /// The Rectangle and Ellipse shapes' drag.
    marquee: MarqueeTool,
    /// The Shape the open outline was started with: a change of Shape ends it unfilled.
    shape: String,
    /// The canvas that began the Lasso outline, including when Alt keeps it open between clicks; the other canvases
    /// run an idle tool, as the selection lassos' do (#26498).
    canvas: Option<(DocId, Option<u64>)>,
}

impl OutlineFillState {
    /// An outline is being drawn.
    pub(crate) fn outline_open(&self) -> bool {
        matches!(self.lasso.phase(), SelectPhase::Outline { .. })
    }

    /// Ends the open outline without filling: another tool is selected.
    pub(crate) fn end_outline(&mut self) {
        self.lasso.reset();
        self.marquee.reset();
        self.canvas = None;
    }

    /// Ends the open outline unfilled when its document or window closes or its canvas is no longer shown.
    pub(crate) fn retain_canvas(&mut self, keep: impl FnOnce(DocId, Option<u64>) -> bool) {
        if self.canvas.is_some_and(|(doc, window)| !keep(doc, window)) {
            self.end_outline();
        }
    }
}

/// The tool for one pass.
pub(crate) fn tool<'a>(scope: &'a ToolScope<'a>, state: &'a mut OutlineFillState, host: CanvasHost) -> FamilyTool<'a> {
    let (probe, shape, canvas) = scope.with_app(|app| {
        (
            FillProbe(PcSelection::of(app)),
            app.ui.tool_options.outline_fill_shape.clone(),
            app.session.documents().get(host.idx).map(|state| (state.doc.id, host.window)),
        )
    });
    if state.shape != shape {
        state.end_outline();
        state.shape.clone_from(&shape);
    }
    let marquee = match shape.as_str() {
        "rectangle" => Some(MarqueeKind::Rectangle),
        "ellipse" => Some(MarqueeKind::Ellipse),
        _ => None,
    };
    if let Some(kind) = marquee {
        state.marquee.kind(kind);
    }
    Box::new(OutlineFillTool { state: RefCell::new(state), probe, marquee: marquee.is_some(), canvas })
}

/// Fills each outline the pass closed. An outline of fewer than three points (a click) fills nothing.
pub(crate) fn drain(app: &mut PhotocraftApp, state: &mut OutlineFillState, _response: &ToolHostResponse) {
    let mut events = state.lasso.take_events();
    events.extend(state.marquee.take_events());
    for event in events {
        let SelectEvent::Commit { shape, .. } = event else { continue };
        let points = match shape {
            SelectionShape::Polygon(points) => points,
            SelectionShape::Rectangle(r) => vec![Point::new(r.x0, r.y0), Point::new(r.x1, r.y0), Point::new(r.x1, r.y1), Point::new(r.x0, r.y1)],
            SelectionShape::Ellipse(r) => ellipse(r),
            _ => continue,
        };
        fill(app, &points);
    }
}

/// The ellipse inscribed in `r` as a polygon with a vertex about every pixel and a half of its rim (at least 32), so
/// its anti-aliased fill and stroke read as a smooth curve.
fn ellipse(r: Rect) -> Vec<Point> {
    let (c, a, b) = (r.center(), r.width() / 2.0, r.height() / 2.0);
    let rim = std::f64::consts::PI * (3.0 * (a + b) - ((3.0 * a + b) * (a + 3.0 * b)).max(0.0).sqrt());
    let n = (rim / 1.5).ceil().clamp(32.0, 4096.0) as usize;
    (0..n)
        .map(|i| {
            let t = std::f64::consts::TAU * i as f64 / n as f64;
            Point::new(c.x + a * t.cos(), c.y + b * t.sin())
        })
        .collect()
}

/// Runs `paint.outlineFill` over `points` (document units) with the options bar's settings. A Bitmap document answers
/// with the reference's alert, as the Paint Bucket's does, and so does Average with nothing to average; any other
/// refusal goes to the status bar.
pub(crate) fn fill(app: &mut PhotocraftApp, points: &[Point]) {
    crate::canvas::paint_tool::clear_off_on_background(app, Tool::OutlineFill);
    let o = &app.ui.tool_options;
    let mode = if o.outline_fill_clear {
        "clear"
    } else if o.outline_fill_behind {
        "behind"
    } else {
        o.outline_fill_blend_mode.label()
    };
    let params = json!({
        "points": points.iter().map(|p| [p.x, p.y]).collect::<Vec<_>>(),
        "opacity": o.outline_fill_opacity.clamp(1.0, 100.0),
        "mode": mode,
        "antiAlias": o.anti_alias,
        "source": if o.outline_fill_average { "average" } else { "foreground" },
        "sampleLayer": if o.outline_fill_all_layers { "all" } else { "current" },
        "style": o.outline_fill_style,
        "strokeWidth": o.outline_fill_stroke_width.clamp(1.0, 250.0),
        "strokeLocation": o.outline_fill_stroke_location,
        "feather": o.outline_fill_feather.clamp(0.0, 250.0),
        "newLayer": o.outline_fill_makes_layer(),
        "target": crate::canvas::strokes::paint_target(app),
    });
    match app.run("paint.outlineFill", params) {
        Ok(_) => {}
        Err(e) if e == photocraft_engine::paint_cmds::OUTLINE_BITMAP_REFUSAL => {
            let _ = crate::dialogs::alerts::alert(app, tl!(photocraft_engine::paint_cmds::OUTLINE_BITMAP_REFUSAL));
        }
        Err(e) if e == photocraft_engine::paint_cmds::OUTLINE_AVERAGE_EMPTY => {
            let _ = crate::dialogs::alerts::alert(app, tl!(photocraft_engine::paint_cmds::OUTLINE_AVERAGE_EMPTY));
        }
        Err(e) => {
            app.ui.status = e;
            app.ui.status_error = true;
        }
    }
}

/// The document as the outline sees it: never a selection, so a press inside the selection draws (the Lasso would drag
/// the selection) and Shift or Alt at the first press latch no selection operation. The fill still keeps to the
/// selection: the engine clips it.
struct FillProbe(PcSelection);

impl SelectionProbe for FillProbe {
    fn document(&self) -> u64 {
        self.0.document()
    }

    fn size(&self) -> PixelSize {
        self.0.size()
    }

    fn has_selection(&self) -> bool {
        false
    }

    fn inside_selection(&self, _at: Point) -> bool {
        false
    }
}

struct OutlineFillTool<'a> {
    /// In a `RefCell` because the lasso paints through its pass, which needs `&mut` while `paint` takes `&self`.
    state: RefCell<&'a mut OutlineFillState>,
    probe: FillProbe,
    /// The outline is a marquee drag (Shape: Rectangle or Ellipse), not the Lasso's.
    marquee: bool,
    canvas: Option<(DocId, Option<u64>)>,
}

impl OutlineFillTool<'_> {
    /// Runs `f` on the lasso, or the marquee for a Rectangle or Ellipse, as a pass over this pass's probe.
    fn with<R>(&self, f: impl FnOnce(&mut dyn CanvasTool) -> R) -> R {
        let mut guard = self.state.borrow_mut();
        if self.marquee {
            f(&mut guard.marquee.pass(&self.probe))
        } else if guard.canvas.is_some() && guard.canvas != self.canvas {
            // Other canvases still have the idle tool's cursor, but must not paint or advance the open outline.
            f(&mut LassoTool::new().pass(&self.probe))
        } else {
            f(&mut guard.lasso.pass(&self.probe))
        }
    }
}

impl CanvasTool for OutlineFillTool<'_> {
    fn each_pass(&mut self, cx: &mut ToolContext<'_>) {
        self.with(|t| t.each_pass(cx));
    }

    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        if !self.marquee && pointer.button == PointerButton::Primary {
            let mut state = self.state.borrow_mut();
            if state.canvas != self.canvas {
                state.lasso.reset();
                state.canvas = self.canvas;
                // The pass before this press used an idle tool in this canvas.
                drop(state);
                self.with(|t| t.each_pass(cx));
            }
        }
        self.with(|t| t.press(pointer, cx))
    }

    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.with(|t| t.drag(pointer, cx));
    }

    fn release(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.with(|t| t.release(pointer, cx));
    }

    fn hover(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.with(|t| t.hover(pointer, cx));
    }

    fn cancel(&mut self, reason: CancelReason, cx: &mut ToolContext<'_>) {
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

    /// The tool's own pointer, the arrow with the tool's icon, or the crosshair with Precise Other Cursors (or Caps
    /// Lock): never the Lasso's selection badges, since the outline fills.
    fn cursor(&self, cx: &ToolContext<'_>) -> Cursor {
        if cx.precise() {
            Cursor::Painted(PaintedCursor::Crosshair)
        } else {
            Cursor::Painted(PaintedCursor::pointer_tool(PointerGlyph::Arrow, crate::icons::tool_icon(Tool::OutlineFill)))
        }
    }

    fn takes(&self, button: PointerButton, mods: Mods) -> bool {
        self.with(|t| t.takes(button, mods))
    }

    fn autoscrolls(&self) -> bool {
        self.with(|t| t.autoscrolls())
    }

    fn takes_every_move(&self) -> bool {
        self.with(|t| t.takes_every_move())
    }

    fn access(&self, cx: &ToolContext<'_>) -> Option<ToolAccess> {
        self.with(|t| t.access(cx))
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Freehand("the paint.outlineFill command takes the same outline as points")
    }
}

#[cfg(test)]
#[path = "../../outline_fill_tests.rs"]
mod tests;
