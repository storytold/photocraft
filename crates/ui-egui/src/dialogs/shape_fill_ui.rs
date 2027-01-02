//! The shared Color Picker on a shape's paint, like Photoshop (#2812): a solid-colour shape
//! layer's thumbnail (or Layer › Layer Content Options…) opens it on the fill, and the Fill and
//! Stroke popovers' Color Picker button ([`crate::paint_picker`]) on the fill or the stroke of the
//! selected shape and/or the next shape's colours. The canvas previews a shallow document
//! snapshot; Cancel changes nothing and OK commits exactly one `shape.edit`.

use std::hash::{Hash, Hasher};
use std::sync::Arc;

use craft::color_ui::ui::{ColorPickerDialog, PickedColor};
use craft::theme::Srgba;
use craft::ui::dialog::DialogId;
use photocraft_color::{Color, ColorMode};
use photocraft_doc::{DocId, Document, Fill, LayerContent, LayerId};
use serde_json::{Value, json};

use crate::color_picker_ui::{PickTarget, PickerDomain, inks_model, inks_of, same_inks};
use crate::{PhotocraftApp, color_picker_ui};

const COMMAND: &str = "shape.edit";

pub(crate) struct Preview {
    document: DocId,
    revision: u64,
    dialog: DialogId,
    layer: LayerId,
    color: Color,
    shown: Arc<Document>,
    key: u64,
}

/// Which of a shape's paints the picker edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Paint {
    Fill,
    Stroke,
}

impl Paint {
    fn key(self) -> &'static str {
        match self {
            Paint::Fill => "fill",
            Paint::Stroke => "stroke",
        }
    }
}

/// What a shape-paint picker edits.
#[derive(Clone, Debug)]
pub(crate) struct ShapeTarget {
    /// The paint.
    pub(crate) which: Paint,
    /// The shape layer; `None` for the next shape's colours only.
    pub(crate) layer: Option<LayerId>,
    /// The document of `layer`.
    pub(crate) document: Option<DocId>,
    pub(crate) domain: PickerDomain,
    /// Also set the next shape's colour (the options bar's popover).
    pub(crate) tool: bool,
    /// Opened from a layer thumbnail: edits a solid fill only.
    pub(crate) thumbnail: bool,
    /// The alpha a pick keeps.
    pub(crate) alpha: f32,
    /// The paint was solid when the picker opened: OK on its colour changes nothing. A paint that is not
    /// solid yet changes on OK even with the colour it opened on.
    pub(crate) solid: bool,
}

/// The stop and exact paint a Properties picker opened on.
#[derive(Clone, Debug)]
pub(crate) struct GradientStopTarget {
    pub(crate) document: DocId,
    pub(crate) layer: LayerId,
    pub(crate) which: Paint,
    pub(crate) index: usize,
    paint: Fill,
    rgb: [f32; 3],
}

/// The paint `which` of shape layer `layer`: `Some(None)` when the shape has none (No Color),
/// `None` when the layer is gone or not a shape.
fn paint_of(doc: &Document, layer: LayerId, which: Paint) -> Option<Option<Fill>> {
    match &doc.layer(layer)?.content {
        LayerContent::Shape(sh) => Some(match which {
            Paint::Fill => sh.fill.clone(),
            Paint::Stroke => sh.stroke.as_ref().filter(|s| s.width > 0.0).map(|s| s.paint.clone()),
        }),
        _ => None,
    }
}

pub(crate) fn open_gradient_stop(app: &mut PhotocraftApp, layer: LayerId, which: Paint, index: usize) -> Option<DialogId> {
    let st = app.session.active()?;
    let paint = paint_of(&st.doc, layer, which)??;
    let view = photocraft_engine::gradient_fill_cmds::source_view(&paint);
    let Fill::Gradient { mut stops, .. } = view else { return None };
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    let color = stops.get(index)?.1;
    let rgb = color.to_rgb();
    let target = GradientStopTarget { document: st.doc.id, layer, which, index, paint, rgb };
    let title = color_picker_ui::title_for(tl!("Stop Color"));
    Some(color_picker_ui::open_for(app, &title, Srgba::from_rgb_array(rgb), None, PickTarget::ShapeGradientStop(target)))
}

pub(crate) fn confirm_gradient_stop(app: &mut PhotocraftApp, target: &GradientStopTarget, picked: &PickedColor) -> Result<Value, String> {
    let rgb = picked.color.to_rgb_array();
    let Some(st) = app.session.active().filter(|st| st.doc.id == target.document) else { return Ok(Value::Null) };
    // The system picker hands the opening colour back rounded to 8 bits: OK on it is no edit either. A finer
    // pick (the built-in picker) that rounds to the same hex still is one.
    let eight_bit = rgb.iter().all(|c| (c * 255.0 - (c * 255.0).round()).abs() < 1e-3);
    let unchanged = rgb == target.rgb || (eight_bit && color_picker_ui::hex(rgb) == color_picker_ui::hex(target.rgb));
    if unchanged || paint_of(&st.doc, target.layer, target.which).flatten().as_ref() != Some(&target.paint) {
        return Ok(Value::Null);
    }
    app.run(
        COMMAND,
        json!({
            "layer": target.layer.0,
            "gradientStop": {"paint": target.which.key(), "index": target.index, "color": rgb}
        }),
    )
}

/// The solid fill colour of shape layer `layer`, if it has one (not a gradient, pattern or none).
fn solid_fill(doc: &Document, layer: LayerId) -> Option<Color> {
    match paint_of(doc, layer, Paint::Fill)? {
        Some(Fill::Solid(c)) => Some(c),
        _ => None,
    }
}

fn clamp_alpha(alpha: f32) -> f32 {
    if alpha.is_finite() { alpha.clamp(0.0, 1.0) } else { 1.0 }
}

/// Opens the picker for the active layer when it is a shape filled with a solid colour.
pub(crate) fn open(app: &mut PhotocraftApp) -> Option<DialogId> {
    let st = app.session.active()?;
    let layer = st.active_layer?;
    let color = solid_fill(&st.doc, layer)?;
    let target = ShapeTarget {
        which: Paint::Fill,
        layer: Some(layer),
        document: Some(st.doc.id),
        domain: PickerDomain::for_document(&st.doc),
        tool: false,
        thumbnail: true,
        alpha: color.alpha,
        solid: true,
    };
    let start = Srgba::from_rgb_array(color.to_rgb());
    let kept = (color.mode == ColorMode::Cmyk).then(|| inks_model(color.c));
    Some(color_picker_ui::open_for(app, "Color Picker (Solid Color)", start, kept, PickTarget::Shape(target)))
}

/// Opens the picker from a Fill or Stroke popover on `which` paint of shape `layer` (the
/// selected shape), and of the next shape's colours too when `tool` (the options bar). It opens
/// on the paint's solid colour, else on `fallback`, whose alpha a pick keeps. OK makes the paint
/// that colour, also from No Color or a gradient.
pub(crate) fn open_paint(app: &mut PhotocraftApp, which: Paint, layer: Option<LayerId>, tool: bool, fallback: [f32; 4]) -> Option<DialogId> {
    if layer.is_none() && !tool {
        return None;
    }
    let mut start = Color::rgba(fallback[0], fallback[1], fallback[2], fallback[3]);
    let mut document = None;
    let mut solid = false;
    if let Some(layer) = layer {
        let st = app.session.active()?;
        if let Some(Fill::Solid(c)) = paint_of(&st.doc, layer, which)? {
            start = c;
            solid = true;
        }
        document = Some(st.doc.id);
    }
    let domain = app.session.active().map_or(PickerDomain::Legacy, |st| PickerDomain::for_document(&st.doc));
    let target = ShapeTarget { which, layer, document, domain, tool, thumbnail: false, alpha: clamp_alpha(start.alpha), solid: solid || layer.is_none() };
    let label = match which {
        Paint::Fill => "Color Picker (Fill Color)",
        Paint::Stroke => "Color Picker (Stroke Color)",
    };
    let kept = if start.mode == ColorMode::Cmyk {
        Some(inks_model(start.c))
    } else if layer.is_none() {
        // The tool's own colour's inks (#6695), not the foreground's or background's.
        let o = &app.ui.tool_options;
        let inks = if which == Paint::Stroke { o.shape_stroke_cmyk } else { o.shape_fill_cmyk };
        inks.map(inks_model)
    } else {
        None
    };
    Some(color_picker_ui::open_for(app, label, Srgba::from_rgb_array(start.to_rgb()), kept, PickTarget::Shape(target)))
}

/// Keep explicit inks in CMYK documents and retain the original paint's alpha.
fn picked(t: &ShapeTarget, p: &PickedColor, mode: ColorMode) -> Color {
    let alpha = clamp_alpha(t.alpha);
    if mode == ColorMode::Cmyk
        && let Some(c) = inks_of(p)
    {
        return Color { mode, c, alpha };
    }
    let [r, g, b] = p.color.to_rgb_array();
    Color::rgba(r, g, b, alpha)
}

/// The target layer, unless the dialog has none or is stale (another document is active, or the
/// layer is gone or no longer a shape). `Ok(None)`: only the next shape's colours, which need no
/// document (`idx` is the active one's).
fn target(app: &PhotocraftApp, t: &ShapeTarget, idx: Option<usize>) -> Result<Option<LayerId>, String> {
    let Some(layer) = t.layer else {
        return if t.tool { Ok(None) } else { Err("missing shape layer".into()) };
    };
    let st = idx.and_then(|i| app.session.documents().get(i)).ok_or("no document open")?;
    if t.document != Some(st.doc.id) {
        return Err("the target document is no longer active".into());
    }
    let paint = paint_of(&st.doc, layer, t.which).ok_or("the target layer is no longer a shape")?;
    // The thumbnail's picker edits a solid fill only, as it opened on one.
    if t.thumbnail && !matches!(paint, Some(Fill::Solid(_))) {
        return Err("the target shape layer no longer has a solid colour fill".into());
    }
    Ok(Some(layer))
}

/// OK: apply the new paint, then update the next shape's colour when the picker came from
/// the options bar. A refused edit (a locked layer, a job running on the document) changes neither.
pub(crate) fn confirm(app: &mut PhotocraftApp, t: &ShapeTarget, picker: &PickedColor) -> Result<Value, String> {
    let layer = target(app, t, app.session.active_index())?;
    let mode = app.session.active().map_or(ColorMode::Rgb, |st| st.doc.mode);
    let color = picked(t, picker, mode);
    let [r, g, b] = picker.color.to_rgb_array();
    let rgba = [r, g, b, color.alpha];
    // A locked shape refuses the edit: check first, so the next shape's colour isn't changed either.
    if let Some(layer) = layer
        && app.session.active().is_some_and(|st| {
            let locks = st.doc.effective_locks(layer);
            locks.all || locks.pixels
        })
    {
        return Err("shape layer is locked".into());
    }
    let result = match layer {
        None => json!({"color": rgba}),
        Some(layer) => edit_paint(app, t, layer, color)?,
    };
    // Only once the shape took the colour (or there is none): a refused edit changes nothing.
    if t.tool {
        crate::shape_options::set_tool_paint_with_inks(app, t.which == Paint::Stroke, crate::shape_paint_ui::PaintChange::Color(rgba), inks_of(picker))?;
    }
    Ok(result)
}

/// Commit one paint edit, preserving an unchanged solid colour at its original precision.
fn edit_paint(app: &mut PhotocraftApp, t: &ShapeTarget, layer: LayerId, color: Color) -> Result<Value, String> {
    let which = t.which;
    let same = app.session.active().and_then(|st| paint_of(&st.doc, layer, which)).is_some_and(|paint| {
        let Some(Fill::Solid(original)) = paint else { return false };
        if color.mode == ColorMode::Cmyk {
            original.mode == ColorMode::Cmyk && same_inks(original.c, color.c)
        } else {
            t.domain.same_rgb(Srgba::from_rgb_array(original.to_rgb()), Srgba::from_rgb_array(color.to_rgb()))
        }
    });
    let multiple = !t.thumbnail && crate::shape_options::several_selected(app) && app.session.active().and_then(|st| st.active_layer) == Some(layer);
    if t.solid && same && !multiple {
        return Ok(json!({"layer": layer.0, "unchanged": true}));
    }
    let color = if color.mode == ColorMode::Cmyk { json!(color) } else { json!([color.c[0], color.c[1], color.c[2], color.alpha]) };
    let paint = match which {
        Paint::Fill => color,
        Paint::Stroke => {
            let width = app
                .session
                .active()
                .and_then(|st| st.doc.layer(layer))
                .and_then(|l| match &l.content {
                    LayerContent::Shape(sh) => sh.stroke.as_ref().map(|s| s.width),
                    _ => None,
                })
                .unwrap_or(0.0);
            json!({"color": color, "width": crate::vector_ui::enabled_stroke_width(width)})
        }
    };
    let mut p = json!({"layer": layer.0});
    p[which.key()] = paint;
    if multiple {
        crate::shape_options::edit_selected_shapes(app, layer, &p, None)?;
        return app.run("shape.info", json!({"layer": layer.0}));
    }
    // Layer Content Options names a fill change as a Solid Color fill layer's; the other pickers keep "Edit Shape" (#27157).
    if t.thumbnail && which == Paint::Fill {
        p["stepName"] = json!(photocraft_engine::vector_cmds::MODIFY_COLOR_FILL);
    }
    app.run(COMMAND, p)
}

/// What the canvas shows of the preview, for its version (`region_versions::canvas`): the open picker's colour.
pub(crate) fn canvas_key(app: &PhotocraftApp) -> Option<color_picker_ui::ShownKey> {
    let (dialog, _) = color_picker_ui::find(app, |t| matches!(t, PickTarget::Shape(_)))?;
    color_picker_ui::shown_key(app, dialog)
}

/// The canvas preview while the picker is open: the document with the shape re-rendered in the
/// picked colour, cached per dialog, revision and colour.
pub(crate) fn display_doc(app: &mut PhotocraftApp, idx: usize) -> Option<(Arc<Document>, u64)> {
    let Some((dialog, PickTarget::Shape(t))) = color_picker_ui::find(app, |t| matches!(t, PickTarget::Shape(_))) else {
        app.shape_fill_preview = None;
        return None;
    };
    let (current, opening) = {
        let d = app.framework.dialogs.get_by_id::<ColorPickerDialog>(dialog)?;
        (d.current()?, d.opening())
    };
    // OK on the opening colour changes a paint that isn't solid yet (No Color, a gradient), so
    // that one previews too.
    if t.solid && opening.is_some_and(|o| t.domain.same_rgb(o.color, current.color) && inks_of(&o) == inks_of(&current)) {
        return None;
    }
    let layer = target(app, &t, Some(idx)).ok()??;
    let which = t.which;
    let st = app.session.documents().get(idx)?;
    let color = picked(&t, &current, st.doc.mode);
    if let Some(p) = &app.shape_fill_preview
        && p.document == st.doc.id
        && p.revision == st.revision
        && p.dialog == dialog
        && p.layer == layer
        && p.color == color
    {
        return Some((p.shown.clone(), p.key));
    }
    let mut doc = (*st.doc).clone();
    if let LayerContent::Shape(sh) = &mut doc.layer_mut(layer)?.content {
        match which {
            Paint::Fill => sh.fill = Some(Fill::Solid(color)),
            // A stroke that is off (none, or 0 px) previews as OK makes it: on, at its enabled
            // width, with `shape.edit`'s default style when the shape has none.
            Paint::Stroke => {
                let stroke = sh.stroke.get_or_insert_with(Default::default);
                stroke.width = crate::vector_ui::enabled_stroke_width(stroke.width);
                stroke.paint = Fill::Solid(color);
            }
        }
        photocraft_engine::vector_cmds::refresh_shape(&st.doc, sh);
    }
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    (st.doc.id.0, st.revision, dialog, layer.0, which.key()).hash(&mut hash);
    (color.mode == ColorMode::Cmyk).hash(&mut hash);
    for component in color.c.into_iter().chain([color.alpha]) {
        component.to_bits().hash(&mut hash);
    }
    let key = (1 << 46) | (hash.finish() & ((1 << 40) - 1));
    let shown = Arc::new(photocraft_engine::mode_cmds::display_document(&doc).unwrap_or(doc));
    app.shape_fill_preview = Some(Preview { document: st.doc.id, revision: st.revision, dialog, layer, color, shown: shown.clone(), key });
    Some((shown, key))
}

#[cfg(test)]
#[path = "shape_fill_history_name_tests.rs"]
mod shape_fill_history_name_tests;
#[cfg(test)]
mod tests;
