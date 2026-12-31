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

/// The largest box of `aspect` (width over height) inside the drag's box `drawn`: from the corner opposite the pointer
/// `at`, which is the press, or centred on the press with `from_centre`.
fn proportional_box(drawn: Rect, at: Point, from_centre: bool, aspect: f64) -> Rect {
    let (w, h) = if drawn.width() > drawn.height() * aspect { (drawn.height() * aspect, drawn.height()) } else { (drawn.width(), drawn.width() / aspect) };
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
        let rect = proportional_box(rect.abs(), space.view.to_doc(pointer.pos), pointer.mods.alt, aspect);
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
