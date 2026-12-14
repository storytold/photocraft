//! Stroke layers (#6821): brush strokes kept as editable paths (each point with its own width and
//! opacity) instead of pixels. `layer.new.strokeLayer` adds one; the Brush (`paint.stroke`) adds a
//! stroke to it; Layer › Rasterize › Layer turns it into a pixel layer. The rendered pixels live in
//! [`StrokeLayer::cache`], redrawn here whenever the strokes change.

use photocraft_color::PixelFormat;
use photocraft_doc::{Document, Layer, LayerContent, LayerId, StrokeLayer, VectorStroke};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::{EngineError, Result, Session};

/// Renders every stroke of `layer` again into its cache, in `format`. The pixels are kept past the
/// canvas too, so strokes drawn over the edge are still there after the layer moves back in.
pub fn refresh(layer: &mut StrokeLayer, format: PixelFormat) {
    layer.cache = photocraft_vector::strokes::render_strokes(layer, format);
}

/// Maps every point of `layer` through `a` (widths scale by the map's linear size) and draws the
/// strokes again in the cache's format.
pub fn transform(layer: &mut StrokeLayer, a: &photocraft_geom::Affine) {
    let [m0, m1, m2, m3, tx, ty] = a.m;
    let k = (m0 * m3 - m1 * m2).abs().sqrt();
    let k = if k.is_finite() { k as f32 } else { 1.0 };
    for p in layer.strokes.iter_mut().flat_map(|s| s.points.iter_mut()) {
        let (x, y) = (f64::from(p.x), f64::from(p.y));
        p.x = (m0 * x + m2 * y + tx) as f32;
        p.y = (m1 * x + m3 * y + ty) as f32;
        p.width *= k;
    }
    let format = layer.cache.format();
    refresh(layer, format);
}

/// Why `stroke` can't be added: a point that is not finite, or a width or opacity outside its range.
pub fn stroke_refusal(stroke: &VectorStroke) -> Option<&'static str> {
    if stroke.points.is_empty() {
        return Some("a stroke needs at least one point");
    }
    let finite = stroke.points.iter().all(|p| p.x.is_finite() && p.y.is_finite() && p.width.is_finite() && p.opacity.is_finite());
    if !finite || !stroke.hardness.is_finite() || !stroke.color.c.iter().chain([&stroke.color.alpha]).all(|v| v.is_finite()) {
        return Some("a stroke point, width, opacity or colour is not a finite number");
    }
    if stroke.points.iter().any(|p| p.width < 0.0 || !(0.0..=1.0).contains(&p.opacity)) {
        return Some("a stroke's width must not be negative and its opacity must be 0..1");
    }
    None
}

/// Adds `stroke` on top of stroke layer `id`'s strokes and redraws the area it covers, as one
/// history step named `label`. Returns the area that changed.
pub fn add_stroke(s: &mut Session, id: LayerId, stroke: VectorStroke, label: &str) -> Result<Rect> {
    if let Some(why) = stroke_refusal(&stroke) {
        return Err(EngineError::Other(why.into()));
    }
    s.edit(label, |doc, _| {
        let format = doc.pixel_format();
        let locks = doc.effective_locks(id);
        if locks.all || locks.pixels {
            return Err(EngineError::Other("the stroke layer's pixels are locked".into()));
        }
        let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
        let LayerContent::Strokes(st) = &mut l.content else {
            return Err(EngineError::Other(format!("layer {} is not a stroke layer", id.0)));
        };
        let area = photocraft_vector::strokes::stroke_bounds(&stroke).unwrap_or(Rect::EMPTY);
        st.strokes.push(stroke);
        if st.cache.format() != format {
            // A layer whose pixels were stored in another format (a mode change) is drawn anew.
            refresh(st, format);
        } else {
            photocraft_vector::strokes::render_strokes_area(st, area);
        }
        Ok(area)
    })
}

/// `layer.new.strokeLayer`: an empty stroke layer above the active layer, made active.
pub fn new_stroke_layer(s: &mut Session, p: &Value) -> Result<Value> {
    if let Some(why) = s.active().and_then(|d| crate::new_layer::mode_refusal(d.doc.mode)) {
        return Err(EngineError::Other(why.replace("New Layer", "New Stroke Layer")));
    }
    let name = match p.get("name") {
        None | Some(Value::Null) => None,
        Some(Value::String(n)) => Some(n.clone()),
        Some(_) => return Err(EngineError::BadParams { cmd: "layer.new.strokeLayer".into(), msg: "\"name\" must be a string".into() }),
    };
    let id = s.edit("New Stroke Layer", |doc, active| {
        let place = crate::layer_place::new_plain_layer(doc, *active, false, false);
        let name = name.clone().unwrap_or_else(|| doc.next_layer_name("Stroke Layer"));
        let layer = Layer::new(name, LayerContent::Strokes(StrokeLayer::new(doc.pixel_format())));
        let id = crate::layer_place::insert_new(doc, *active, layer, place);
        *active = Some(id);
        Ok(id)
    })?;
    Ok(json!({ "layer": id.0 }))
}

/// Whether `doc`'s layer `id` is a stroke layer.
pub fn is_stroke_layer(doc: &Document, id: LayerId) -> bool {
    doc.layer(id).is_some_and(|l| matches!(l.content, LayerContent::Strokes(_)))
}
