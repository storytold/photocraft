//! The Pen tools keep a stroke of their own, so the shape tools can start with a black 1 px one (#13228, #31020).

use super::{Deserialize, PlainData, Serialize, Tool, ToolOptions};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, PlainData)]
#[serde(default)]
struct Stroke {
    width: f32,
    color: [f32; 4],
    cmyk: Option<[f32; 4]>,
    style: crate::shape_stroke_ui::StrokeOptions,
    gradient: Option<photocraft_doc::Fill>,
}

/// The Pen tools' starting stroke: off.
impl Default for Stroke {
    fn default() -> Self {
        Self { width: 0.0, color: [1.0; 4], cmyk: None, style: Default::default(), gradient: None }
    }
}

impl Stroke {
    fn of(o: &ToolOptions) -> Self {
        Self {
            width: o.stroke_width,
            color: o.shape_stroke_color,
            cmyk: o.shape_stroke_cmyk,
            style: o.shape_stroke.clone(),
            gradient: o.shape_stroke_gradient.clone(),
        }
    }

    fn apply(self, o: &mut ToolOptions) {
        o.stroke_width = self.width;
        o.shape_stroke_color = self.color;
        o.shape_stroke_cmyk = self.cmyk;
        o.shape_stroke = self.style;
        o.shape_stroke_gradient = self.gradient;
    }

    fn sanitize(&mut self) {
        // Apply the existing saved-stroke policy only on restore, not to a live tool switch's explicit settings.
        self.width = if self.width.is_nan() { 0.0 } else { self.width.clamp(0.0, 288.0) };
        if self.style.stroke(3.0, photocraft_doc::Fill::Solid(photocraft_doc::Color::BLACK)).validate().is_err() {
            self.style = Default::default();
        }
    }
}

/// The stroke of the group that is not active. The public stroke fields of [`ToolOptions`] are the active group's.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, PlainData)]
#[serde(default)]
pub(crate) struct StrokeMemory {
    pen_active: bool,
    inactive: Stroke,
}

/// The tools with a stroke of their own. Every other tool shares the shape tools' stroke, so one
/// set with a selection tool or by a control request still reaches the next shape.
fn is_pen_tool(tool: Tool) -> bool {
    matches!(tool, Tool::Pen | Tool::FreeformPen | Tool::CurvaturePen)
}

impl ToolOptions {
    pub(crate) const STROKE_OPTION_KEYS: [&'static str; 5] =
        ["stroke_width", "shape_stroke_color", "shape_stroke_cmyk", "shape_stroke", "shape_stroke_gradient"];

    pub(crate) fn needs_shape_stroke_sync(&self, tool: Tool) -> bool {
        self.shape_stroke_memory.as_ref().is_some_and(|memory| memory.pen_active != is_pen_tool(tool))
    }

    pub(crate) fn sanitize_shape_stroke_memory(&mut self) {
        if let Some(memory) = &mut self.shape_stroke_memory {
            memory.inactive.sanitize();
        }
    }

    /// Bring in the stroke of `tool`'s group; a legacy record deliberately keeps one stroke for both.
    pub(crate) fn sync_shape_stroke(&mut self, tool: Tool) {
        if !self.needs_shape_stroke_sync(tool) {
            return;
        }
        let live = Stroke::of(self);
        if let Some(memory) = &mut self.shape_stroke_memory {
            memory.pen_active = is_pen_tool(tool);
            let next = std::mem::replace(&mut memory.inactive, live);
            next.apply(self);
        }
    }

    /// Before Reset Tool changes a shape tool's stroke: a legacy record's shared stroke stays the Pen's.
    pub(crate) fn prepare_shape_stroke_reset(&mut self, tool: Tool) {
        if self.shape_stroke_memory.is_none() && !is_pen_tool(tool) {
            self.shape_stroke_memory = Some(StrokeMemory { pen_active: false, inactive: Stroke::of(self) });
        }
        self.sync_shape_stroke(tool);
    }
}
