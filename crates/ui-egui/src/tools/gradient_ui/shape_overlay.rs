//! On-canvas handles for a shape layer's gradient fill or stroke: the Gradient Fill layer's `GradientOverlay` over the
//! active shape layer's gradient paint. They show while the Gradient tool is active, and once the Fill or Stroke
//! chip's Gradient tab was opened for that layer, until the active layer, the document or the tool changes: the
//! chip's popover closes on the press that grabs a handle, so the handles outlast it. A drag of a handle, stop or midpoint previews the
//! shape in the same pass; its release (and a click that adds a stop, or a key) runs one `shape.edit`.

use craft::behavior::EditEvent;
use craft::behavior::kurbo::Point;
use craft::color_ui::gradient::{StopRows, StopRules};
use craft::draw::ui::gradient::{GradientLine, GradientOverlay, LineGradient};
use craft::ui::contract::{Bind, Show as _};
use egui::{Rect, Ui};
use photocraft_doc::{DocId, Fill, LayerContent, LayerId, ShapeLayer};
use serde_json::{Value, json};

use super::stops;
use crate::PhotocraftApp;
use crate::shape_fill_ui::Paint;
use crate::state::Tool;

/// A chip's Gradient tab opened for shape `layer` (`None`: the next shape's colours) of document `doc`, with `tool`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct GradientTab {
    pub(crate) which: Paint,
    pub(crate) doc: Option<DocId>,
    pub(crate) layer: Option<LayerId>,
    pub(crate) tool: Tool,
}

/// Records that a chip's Gradient tab for `which` is open. Its handles stay on the canvas after the tab closes, while
/// the same layer stays active with the same tool.
pub(crate) fn tab_shown(app: &mut PhotocraftApp, which: Paint, layer: Option<LayerId>) {
    let doc = app.session.active().map(|st| st.doc.id);
    app.ui.shape_gradient_tab = Some(GradientTab { which, doc, layer, tool: app.ui.tool });
    app.ui.shape_gradient_paint = Some(which);
}

/// The paint `which` of `sh` when it is a gradient.
fn gradient_of(sh: &ShapeLayer, which: Paint) -> Option<&Fill> {
    let paint = match which {
        Paint::Fill => sh.fill.as_ref(),
        Paint::Stroke => sh.stroke.as_ref().filter(|s| s.width > 0.0).map(|s| &s.paint),
    };
    paint.filter(|f| matches!(f, Fill::Gradient { .. }))
}

/// The frame a shape's gradient is laid out in, as the shape renderer lays it out: the bounds of the path it draws
/// (Align Edges' path when that is on) with Align with layer, else the canvas.
fn frame_of(sh: &ShapeLayer, fill: &Fill, canvas: photocraft_geom::Rect) -> Option<[f32; 4]> {
    if let Fill::Gradient { align: false, .. } = fill {
        return Some([canvas.x0 as f32, canvas.y0 as f32, canvas.x1 as f32, canvas.y1 as f32]);
    }
    let aligned = photocraft_vector::align_edges::aligned_path(sh, photocraft_vector::DEFAULT_TOLERANCE);
    let (x0, y0, x1, y1) = aligned.as_ref().unwrap_or(&sh.path).control_bounds()?;
    Some([x0 as f32, y0 as f32, x1 as f32, y1 as f32])
}

/// What the handles edit this pass: the active shape layer, the paint, its gradient and frame.
struct Target {
    layer: LayerId,
    which: Paint,
    shape: ShapeLayer,
    fill: Fill,
    frame: [f32; 4],
}

fn target(app: &PhotocraftApp) -> Option<Target> {
    let st = app.session.active()?;
    let layer = st.active_layer?;
    let l = st.doc.layer(layer)?;
    let LayerContent::Shape(sh) = &l.content else { return None };
    // A hidden or locked shape takes no edit: no handles.
    let path = st.doc.path_of(layer)?;
    if !st.doc.shown_at(&path) || st.doc.locks_at(&path).any() {
        return None;
    }
    let tab = app.ui.shape_gradient_tab.filter(|t| t.doc == Some(st.doc.id) && t.layer == Some(layer) && t.tool == app.ui.tool);
    let (which, fill) = match tab {
        // The open tab's paint, and only that one.
        Some(t) => (t.which, gradient_of(sh, t.which)?),
        None if app.ui.tool == Tool::Gradient => {
            // The paint last opened in a chip first, then the other.
            let first = app.ui.shape_gradient_paint.unwrap_or(Paint::Fill);
            let second = if first == Paint::Fill { Paint::Stroke } else { Paint::Fill };
            [first, second].into_iter().find_map(|w| gradient_of(sh, w).map(|f| (w, f)))?
        }
        None => return None,
    };
    let frame = frame_of(sh, fill, st.doc.bounds())?;
    Some(Target { layer, which, shape: sh.clone(), fill: fill.clone(), frame })
}

fn point(p: [f32; 2]) -> Point {
    Point::new(f64::from(p[0]), f64::from(p[1]))
}

/// `fill` with the line and stops of `value`: the angle, scale and offset that put its ends on the line in `frame`.
fn edited(fill: &Fill, frame: [f32; 4], value: &LineGradient) -> Fill {
    let mut out = stops::apply(fill, &value.stops);
    if let Fill::Gradient { style, angle, scale, offset, .. } = &mut out {
        let at = |p: Point| [p.x as f32, p.y as f32];
        let (a, s, o) = photocraft_compose::gradient_fill::from_handles_in(*style, at(value.line.start), at(value.line.end), frame, *angle);
        (*angle, *scale, *offset) = (a, s, o);
    }
    out
}

/// `shape.edit` params that give `layer`'s paint `which` the gradient `fill`.
fn edit_params(layer: LayerId, which: Paint, fill: &Fill) -> Value {
    let paint = crate::shape_paint_ui::paint_param(fill);
    match which {
        Paint::Fill => json!({"layer": layer.0, "fill": paint}),
        Paint::Stroke => json!({"layer": layer.0, "stroke": {"color": paint}}),
    }
}

/// The shape with its paint `which` replaced by `fill`, for the picture of a running drag.
fn previewed(mut shape: ShapeLayer, which: Paint, fill: Fill) -> LayerContent {
    match which {
        Paint::Fill => shape.fill = Some(fill),
        Paint::Stroke => {
            if let Some(stroke) = shape.stroke.as_mut() {
                stroke.paint = fill;
            }
        }
    }
    LayerContent::Shape(shape)
}

/// Shows the handles over the active shape layer's gradient and returns the layer content a running drag proposes this
/// pass, for the picture of the same pass. `None` when no handles show, nothing is being dragged, or the pass committed.
/// `at` is the canvas body rect.
pub(crate) fn show(app: &mut PhotocraftApp, ui: &mut Ui, at: Rect) -> Option<(LayerId, LayerContent)> {
    // ⌘ is the Move tool while the Gradient tool is active (`hold_keys::cmd_moves`): the handles step aside.
    if app.ui.tool == Tool::Gradient && craft::ui::runtime::pointer::mods(ui.ctx()).cmd && crate::canvas::tools::takes_command_stand_in(Tool::Gradient) {
        return None;
    }
    let Target { layer, which, shape, fill, frame } = target(app)?;
    let (start, end) = photocraft_compose::gradient_fill::fill_handles_in(&fill, frame)?;
    let Fill::Gradient { style, reverse, .. } = &fill else { return None };
    let value = LineGradient::new(GradientLine::new(point(start), point(end)), stops::of_fill(&fill));
    let sampler = stops::sampler(app.session.tools.foreground, app.session.tools.background);
    let label = match which {
        Paint::Fill => tl!("Fill gradient"),
        Paint::Stroke => tl!("Stroke gradient"),
    };
    let mut overlay = GradientOverlay::new(label, Bind::given(value))
        .style(super::live_overlay::style_of(*style))
        .midpoints(true)
        .rules(StopRules::new(StopRows::Split))
        .sampler(&sampler);
    if *reverse {
        overlay = overlay.reverse();
    }
    let out = overlay.show_at(ui, at);
    if let Some(requested) = &out.color_requested {
        let _ = crate::shape_fill_ui::open_stop(app, which, Some(layer), false, &fill, requested.index);
    }
    match out.edit.events.ended() {
        Some(EditEvent::Commit { after, .. } | EditEvent::Set { after, .. }) => {
            let next = edited(&fill, frame, after);
            if next != fill
                && let Err(error) = app.run("shape.edit", edit_params(layer, which, &next))
            {
                app.ui.status = error;
                app.ui.status_error = true;
            }
            None
        }
        Some(_) => None,
        None => {
            let proposed = out.edit.events.value()?;
            Some((layer, previewed(shape, which, edited(&fill, frame, proposed))))
        }
    }
}
