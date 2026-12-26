//! The shape tools' starting stroke (#13228, #31020) without changing the Pen's style.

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

impl Default for Stroke {
    fn default() -> Self {
        Self { width: 0.0, color: [1.0; 4], cmyk: None, style: Default::default(), gradient: None }
    }
}

impl Stroke {
    fn shape_tools() -> Self {
        Self { width: 1.0, color: [0.0, 0.0, 0.0, 1.0], ..Self::default() }
    }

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

/// Only the inactive group is copied; the existing public fields remain the active group's authoritative values.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, PlainData)]
#[serde(default)]
pub(crate) struct StrokeMemory {
    shapes_active: bool,
    fresh_shapes: bool,
    other_explicit: bool,
    inactive: Stroke,
}

impl Default for StrokeMemory {
    fn default() -> Self {
        Self { shapes_active: false, fresh_shapes: true, other_explicit: false, inactive: Stroke::shape_tools() }
    }
}

/// The tools that share the black 1 px starting stroke.
fn is_shape_tool(tool: Tool) -> bool {
    matches!(tool, Tool::Rectangle | Tool::EllipseShape | Tool::Triangle | Tool::Polygon | Tool::Star | Tool::Line | Tool::CustomShape)
}

impl ToolOptions {
    pub(crate) const STROKE_OPTION_KEYS: [&'static str; 5] =
        ["stroke_width", "shape_stroke_color", "shape_stroke_cmyk", "shape_stroke", "shape_stroke_gradient"];

    pub(crate) fn shape_stroke_differs(&self, old: &Self) -> bool {
        Stroke::of(self) != Stroke::of(old)
    }
    /// Record an edit even when its value equals the old factory default (notably No Color).
    pub(crate) fn shape_stroke_edited(&mut self) {
        if let Some(memory) = &mut self.shape_stroke_memory
            && !memory.shapes_active
        {
            memory.other_explicit = true;
        }
    }

    pub(crate) fn needs_shape_stroke_sync(&self, tool: Tool) -> bool {
        self.shape_stroke_memory.as_ref().is_some_and(|memory| memory.shapes_active != is_shape_tool(tool))
    }

    pub(crate) fn sanitize_shape_stroke_memory(&mut self) {
        if let Some(memory) = &mut self.shape_stroke_memory {
            memory.inactive.sanitize();
        }
    }

    /// Switch the real options-bar/inspection/paint fields together; a legacy record deliberately keeps sharing them.
    pub(crate) fn sync_shape_stroke(&mut self, tool: Tool) {
        let Some(mut memory) = self.shape_stroke_memory.take() else { return };
        let next_shapes = is_shape_tool(tool);
        if next_shapes != memory.shapes_active {
            let live = Stroke::of(self);
            if next_shapes && memory.fresh_shapes {
                memory.fresh_shapes = false;
                // A custom stroke supplied before the first tool selection is intentional, not an untouched default.
                if memory.other_explicit || live != Stroke::default() {
                    memory.inactive = live.clone();
                }
            }
            let next = std::mem::replace(&mut memory.inactive, live);
            next.apply(self);
            memory.shapes_active = next_shapes;
        }
        self.shape_stroke_memory = Some(memory);
    }

    /// A reset of a shape tool starts the group's defaults even when settings came from a legacy shared-stroke record.
    /// Preserve that legacy stroke for the other tools before the reset changes any live fields.
    pub(crate) fn prepare_shape_stroke_reset(&mut self, tool: Tool) {
        if is_shape_tool(tool) && self.shape_stroke_memory.is_none() {
            self.shape_stroke_memory = Some(StrokeMemory { shapes_active: true, fresh_shapes: false, other_explicit: false, inactive: Stroke::of(self) });
        } else {
            self.sync_shape_stroke(tool);
        }
    }

    pub(crate) fn finish_shape_stroke_reset(&mut self, tool: Tool) {
        if is_shape_tool(tool) {
            Stroke::shape_tools().apply(self);
        }
    }
}
