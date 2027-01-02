//! The Custom Shape tool's ⇧-drag (#13464): the framework's Shape tool, with ⇧ keeping the chosen shape's own proportions.
//!
//! The framework's ⇧ squares the drag's box on its shorter side, and the shape is then fitted into that square. The
//! reference application draws the largest box of the shape's proportions inside the drag's box, from the press corner
//! (⌥: centred on the press). The framework does not know the shape, so [`CustomShapePass`] lets it draw the whole box and
//! takes the proportional one from it.

use craft::behavior::kurbo::{Point, Rect};
use craft::behavior::{CancelReason, Cursor};
use craft::draw::geometry::ShapeGeometry;
use craft::draw::ui::ShapeDragTool;
use craft::draw::ui::shape_drag::ShapeDragWords;
use craft::keymap::Mods;
use craft::ui::canvas::{CanvasTool, ToolAccess, ToolAction, ToolContext, ToolKey, ToolPath, ToolPointer};
use craft::ui::primitives::{Draw, PaintShape, StrokeWidth};
use craft::ui::runtime::env::Label;

use super::PhotocraftApp;
use super::host::SHAPE_SNAP;
use crate::canvas::tools::ToolScope;

/// The Custom Shape tool for one pass.
pub(super) struct CustomShapePass<'a> {
    pub(super) scope: &'a ToolScope<'a>,
    pub(super) tool: &'a mut ShapeDragTool,
    /// The proportional box of the running ⇧-drag, or of the one released this pass, which `drain` commits.
    pub(super) proportional: &'a mut Option<ShapeGeometry>,
}

/// Width over height of the chosen shape, whose box `presets::shapes::fit` maps to the drag's.
fn chosen_aspect(app: &PhotocraftApp) -> Option<f64> {
    let (x0, y0, x1, y1) = crate::panels::preset_browser::chosen_shape(app)?.path.control_bounds()?;
    (x1 > x0 && y1 > y0).then(|| (x1 - x0) / (y1 - y0))
}

/// The largest box of `aspect` (width over height) inside a box of `width` by `height`, as its size.
fn fitted(width: f64, height: f64, aspect: f64) -> (f64, f64) {
    if width > height * aspect { (height * aspect, height) } else { (width, width / aspect) }
}

/// The largest box of `aspect` (width over height) inside the drag's box `drawn`: from the corner opposite the pointer
/// `at` (the framework's snapped end of the drag), which is the press, or centred on the press with `from_centre`.
///
/// The commit puts a Custom Shape's box on whole pixels, each side on its own, and fits the shape into that box. A size
/// that rounds that way would move the shape off the press corner, so the box is fitted again inside its rounded size
/// here, and the preview, the commit and this box agree. A box that rounds to under a pixel is left for the commit to
/// refuse.
fn proportional_box(drawn: Rect, at: Point, from_centre: bool, aspect: f64) -> Rect {
    let (w, h) = fitted(drawn.width(), drawn.height(), aspect);
    let (whole_w, whole_h) = (w.round(), h.round());
    let (w, h) = if whole_w >= 1.0 && whole_h >= 1.0 { fitted(whole_w, whole_h, aspect) } else { (w, h) };
    let centre = drawn.center();
    if from_centre {
        return Rect::from_center_size(centre, (w, h));
    }
    let x0 = if at.x < centre.x { drawn.x1 - w } else { drawn.x0 };
    let y0 = if at.y < centre.y { drawn.y1 - h } else { drawn.y0 };
    Rect::new(x0, y0, x0 + w, y0 + h)
}

impl CustomShapePass<'_> {
    /// The aspect ⇧ keeps with `mods`; None without ⇧, and for a shape with no box of its own.
    fn kept_aspect(&self, mods: Mods) -> Option<f64> {
        mods.shift.then(|| self.scope.with_app(|app| chosen_aspect(app))).flatten()
    }

    /// The box of the running ⇧-drag.
    fn kept_box(&self) -> Option<Rect> {
        self.tool.shape()?;
        self.proportional.as_ref().map(ShapeGeometry::bounds)
    }
}

/// `pointer` as the framework's tool takes it: without ⇧, whose square would lose the drag's own box.
fn without_shift(pointer: &ToolPointer) -> ToolPointer {
    let mut pointer = *pointer;
    pointer.mods.shift = false;
    pointer
}

impl CanvasTool for CustomShapePass<'_> {
    fn each_pass(&mut self, cx: &mut ToolContext<'_>) {
        self.tool.each_pass(cx);
    }
    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        *self.proportional = None;
        self.tool.press(pointer, cx)
    }
    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        *self.proportional = None;
        let Some(aspect) = self.kept_aspect(pointer.mods) else { return self.tool.drag(pointer, cx) };
        self.tool.drag(&without_shift(pointer), cx);
        let (Some(ShapeGeometry::Custom { rect, .. }), Some(space)) = (self.tool.shape(), cx.space()) else { return };
        // The end the framework drew the box to, snapped as it snaps it, so the press side is the one it drew from.
        let end = cx.snap_to(space.view.to_doc(pointer.pos), SHAPE_SNAP);
        let rect = proportional_box(rect.abs(), end, pointer.mods.alt, aspect);
        let (words, units) = (cx.words::<ShapeDragWords>(), cx.units());
        cx.readout(vec![
            (Label::from(words.width.as_str().to_owned()), units.pixels(rect.width())),
            (Label::from(words.height.as_str().to_owned()), units.pixels(rect.height())),
        ]);
        *self.proportional = Some(ShapeGeometry::Custom { rect, keep_proportions: true });
    }
    fn release(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        // The box at the release, while the framework's tool still has the drag.
        self.drag(pointer, cx);
        let kept = self.proportional.is_some();
        self.tool.release(&if kept { without_shift(pointer) } else { *pointer }, cx);
    }
    fn cancel(&mut self, reason: CancelReason, cx: &mut ToolContext<'_>) {
        *self.proportional = None;
        self.tool.cancel(reason, cx);
    }
    fn key(&mut self, key: &ToolKey, cx: &mut ToolContext<'_>) -> bool {
        self.tool.key(key, cx)
    }
    fn paint(&self, draw: &Draw<'_>, cx: &ToolContext<'_>) {
        let (Some(rect), Some(space), Some(style)) = (self.kept_box(), cx.space(), cx.style()) else { return self.tool.paint(draw, cx) };
        // The framework's outline of a drag, round the proportional box.
        let corners = [(rect.x0, rect.y0), (rect.x1, rect.y0), (rect.x1, rect.y1), (rect.x0, rect.y1)];
        let outline = PaintShape::Polygon(corners.map(|corner| space.view.to_screen(corner.into())).to_vec());
        let overlay = &style.tokens.color.overlay;
        draw.stroke(&outline, StrokeWidth::Thick, style.color(overlay.halo));
        draw.stroke(&outline, StrokeWidth::Medium, style.color(overlay.ghost));
    }
    fn cursor(&self, cx: &ToolContext<'_>) -> Cursor {
        self.tool.cursor(cx)
    }
    fn access(&self, cx: &ToolContext<'_>) -> Option<ToolAccess> {
        let access = self.tool.access(cx)?;
        let Some(rect) = self.kept_box() else { return Some(access) };
        let (words, units) = (cx.words::<ShapeDragWords>(), cx.units());
        let size = words.size.fill(&[("width", &units.pixels(rect.width())), ("height", &units.pixels(rect.height()))]);
        Some(access.value(size).bounds(rect))
    }
    fn command_form(&self) -> ToolPath {
        self.tool.command_form()
    }
}

#[cfg(test)]
#[path = "custom_shape_shift_proportions_tests.rs"]
mod custom_shape_shift_proportions_tests;
