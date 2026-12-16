//! Stroke layers (#6821): brush strokes kept as editable paths (each point with its own width and
//! opacity) instead of pixels. `layer.new.strokeLayer` adds one; the Brush (`paint.stroke`) adds a
//! stroke to it; Layer › Rasterize › Layer turns it into a pixel layer. The rendered pixels live in
//! [`StrokeLayer::cache`], redrawn here whenever the strokes change.

use std::collections::HashMap;
use std::sync::Arc;

use photocraft_color::{Color, PixelFormat};
use photocraft_doc::{Document, Layer, LayerContent, LayerId, StrokeLayer, StrokePoint, VectorStroke};
use photocraft_geom::{Affine, Rect};
use photocraft_raster::{Interrupt, Surface};
use serde_json::{Value, json};

use crate::{EngineError, Result, Session};

/// Renders every stroke of `layer` again into its cache, in `format`. The pixels are kept past the
/// canvas too, so strokes drawn over the edge are still there after the layer moves back in.
pub fn refresh(layer: &mut StrokeLayer, format: PixelFormat) {
    layer.cache = photocraft_vector::strokes::render_strokes(layer, format);
}

/// How much `a` scales a stroke's width: its linear size, `sqrt(|det|)`. A map whose size
/// overflows an `f32` gives infinity (NaN from a NaN map), so the widths it maps are not finite
/// and [`stroke_refusal`] refuses them, rather than keeping the strokes at their old width.
fn width_scale(a: &Affine) -> f32 {
    let [m0, m1, m2, m3, ..] = a.m;
    (m0 * m3 - m1 * m2).abs().sqrt() as f32
}

/// Whether `a` keeps a round brush tip round: a move, rotation, mirror and uniform scale, without
/// shear or a scale that differs between directions. Only such a map keeps a stroke a stroke of
/// round dabs; the others are refused ([`transform_refusal`]).
pub fn keeps_tips_round(a: &Affine) -> bool {
    let [m0, m1, m2, m3, ..] = a.m;
    let (n0, n1) = (m0.hypot(m1), m2.hypot(m3));
    let tol = 1e-4 * n0.max(n1);
    (n0 - n1).abs() <= tol && (m0 * m2 + m1 * m3).abs() <= tol * n0.max(n1)
}

/// Why stroke layer `name` can't be transformed by `a`: a skew or a scale that differs between
/// width and height would turn its round dabs into ellipses, which a stroke can't keep.
pub fn transform_refusal(name: &str, a: &Affine) -> Option<String> {
    (!keeps_tips_round(a)).then(|| {
        format!(
            "stroke layer \"{name}\" keeps round brush tips, so it can be moved, rotated, flipped and scaled evenly but not skewed or scaled more one way than the other; rasterize it first (Layer › Rasterize › Layer)"
        )
    })
}

/// Whole-pixel bounds of what `layer`'s strokes cover once mapped through `a` as [`transform`]
/// maps them: what drawing them there costs, whatever the map does to the layer's bounding box.
pub fn transformed_bounds(layer: &StrokeLayer, a: &Affine) -> Rect {
    let [m0, m1, m2, m3, tx, ty] = a.m;
    let k = f64::from(width_scale(a));
    let (mut x0, mut y0, mut x1, mut y1) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    for p in layer.strokes.iter().flat_map(|s| s.points.iter()) {
        let (x, y) = (f64::from(p.x), f64::from(p.y));
        let (nx, ny) = (m0 * x + m2 * y + tx, m1 * x + m3 * y + ty);
        let r = f64::from(p.width.max(0.0)) * k / 2.0 + 1.0;
        x0 = x0.min(nx - r);
        y0 = y0.min(ny - r);
        x1 = x1.max(nx + r);
        y1 = y1.max(ny + r);
    }
    if !(x0.is_finite() && y0.is_finite() && x1.is_finite() && y1.is_finite()) {
        return Rect::EMPTY;
    }
    let ix = |v: f64| v.clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32;
    Rect::new(ix(x0.floor()), ix(y0.floor()), ix(x1.ceil()), ix(y1.ceil()))
}

/// Whether any stroke layer of `layers` (groups included) holds a stroke.
pub fn has_strokes(layers: &[Layer]) -> bool {
    let mut any = false;
    each_stroke_layer(layers, &mut |st| any |= !st.strokes.is_empty());
    any
}

/// `p` mapped through `a`, its width scaled by `k` (the map's [`width_scale`]).
fn map_point(p: &mut StrokePoint, a: &Affine, k: f32) {
    let [m0, m1, m2, m3, tx, ty] = a.m;
    let (x, y) = (f64::from(p.x), f64::from(p.y));
    p.x = (m0 * x + m2 * y + tx) as f32;
    p.y = (m1 * x + m3 * y + ty) as f32;
    p.width *= k;
}

/// `strokes` with every point mapped through `a` (widths scaled by its [`width_scale`]). Strokes
/// that share one point list (as a loaded file's strokes naming one blob do) share its one mapped
/// copy, so a transform copies each list once, not once per stroke naming it.
fn map_strokes(strokes: &[VectorStroke], a: &Affine) -> Vec<VectorStroke> {
    let k = width_scale(a);
    let mut mapped: HashMap<*const Vec<StrokePoint>, Arc<Vec<StrokePoint>>> = HashMap::new();
    strokes
        .iter()
        .map(|s| {
            let points = mapped
                .entry(Arc::as_ptr(&s.points))
                .or_insert_with(|| {
                    Arc::new(
                        s.points
                            .iter()
                            .map(|p| {
                                let mut p = *p;
                                map_point(&mut p, a, k);
                                p
                            })
                            .collect(),
                    )
                })
                .clone();
            VectorStroke { points, ..s.clone() }
        })
        .collect()
}

/// Maps every point of `layer` through `a` (widths scale by the map's linear size) and draws the
/// strokes again in the cache's format. `Err`, with the layer as it was, when the mapped strokes
/// can't be kept ([`stroke_refusal`]); it is never cancelled.
pub fn transform(layer: &mut StrokeLayer, a: &Affine) -> Result<()> {
    transform_with(layer, a, &Interrupt::NONE)
}

/// Maps every point of `layer` through `a` without drawing the strokes again: for a map the caller
/// has already applied exactly to the layer's pixels (a move by whole pixels, a canvas turn or
/// flip), which keep the strokes' width and so their drawn pixels.
pub fn map_points(layer: &mut StrokeLayer, a: &Affine) {
    layer.strokes = Arc::new(map_strokes(&layer.strokes, a));
}

/// [`transform`] that stops when `ctl` is cancelled (a cancelled Free Transform), with `Err` and
/// the layer's cache left as it was.
pub fn transform_with(layer: &mut StrokeLayer, a: &Affine, ctl: &Interrupt) -> Result<()> {
    let mut mapped = layer.clone();
    mapped.strokes = Arc::new(map_strokes(&layer.strokes, a));
    // A map that sends a point or width past what a stroke holds (an f32) would commit strokes
    // that can't be drawn or saved: the layer is left as it was.
    if let Some(why) = mapped.strokes.iter().find_map(stroke_refusal) {
        return Err(EngineError::Other(format!("the transformed strokes can't be kept: {why}")));
    }
    let format = layer.cache.format();
    mapped.cache = photocraft_vector::strokes::render_strokes_with(&mapped, format, ctl).map_err(|_| EngineError::Cancelled)?;
    *layer = mapped;
    Ok(())
}

/// The bytes of one tile of `format`'s pixels with alpha, as a stroke layer's cache keeps them.
fn tile_bytes(format: PixelFormat) -> u64 {
    (photocraft_geom::TILE_SIZE as u64).pow(2) * PixelFormat { alpha: true, ..format }.bytes_per_pixel() as u64
}

/// How many tiles of `budget` bytes in `format` can hold.
fn tiles_in(budget: u64, format: PixelFormat) -> usize {
    usize::try_from(budget / tile_bytes(format).max(1)).unwrap_or(usize::MAX)
}

/// Why stroke layer `what` can't be drawn mapped through `a` within `budget` bytes: a mapped point
/// or width that isn't a finite stroke value ([`stroke_refusal`]), or the tiles its mapped strokes
/// reach (not their bounding box), counted only up to what the budget holds.
pub fn transform_cost_refusal(what: &str, layer: &StrokeLayer, a: &Affine, budget: u64) -> Option<String> {
    let mapped = map_strokes(&layer.strokes, a);
    if let Some(why) = mapped.iter().find_map(stroke_refusal) {
        return Some(format!("the transformed {what} can't be kept: {why}; the document was not changed"));
    }
    let format = layer.cache.format();
    photocraft_vector::strokes::tile_count_within(&mapped, tiles_in(budget, format)).is_none().then(|| {
        format!(
            "too large to transform: the transformed {what} would take more than the {} MB Memory Usage allows (Preferences › Performance); the document was not changed",
            budget >> 20
        )
    })
}

/// Pixels a row of a [`color_probe`].
const PROBE_ROW: i32 = 4096;

/// The pixel of a [`color_probe`] that holds the colour of stroke number `i`.
fn probe_rect(i: i32) -> Rect {
    let (x, y) = (i % PROBE_ROW, i / PROBE_ROW);
    Rect::new(x, y, x + 1, y + 1)
}

/// Calls `f` with every stroke layer of `layers`, groups included, in the order
/// [`crate::image_cmds::for_each_layer`] visits them.
fn each_stroke_layer<'a>(layers: &'a [Layer], f: &mut dyn FnMut(&'a StrokeLayer)) {
    for l in layers {
        if let LayerContent::Strokes(st) = &l.content {
            f(st);
        }
        if let Some(ch) = l.children() {
            each_stroke_layer(ch, f);
        }
    }
}

/// The colour of every stroke of `layers` as the samples the strokes are drawn with in `format`,
/// one opaque pixel a stroke. A depth, mode or profile change runs this surface through the same
/// conversion as the layers' pixels, and [`apply_color_probe`] then takes the strokes' colours
/// from it: the editable colours change exactly as pixels of them do, whatever model a colour
/// was kept in.
pub(crate) fn color_probe(layers: &[Layer], format: PixelFormat) -> Surface {
    let format = PixelFormat { alpha: true, ..format };
    let nc = format.mode.color_channels();
    let mut probe = Surface::new(format);
    let mut i = 0;
    each_stroke_layer(layers, &mut |st| {
        for stroke in st.strokes.iter() {
            let mut px = photocraft_vector::strokes::native_color(&stroke.color, &format);
            px.resize(nc, 0.0);
            px.push(1.0);
            probe.write_region(probe_rect(i), &px);
            i += 1;
        }
    });
    probe
}

/// Sets every stroke colour of `layers` from `probe` (a [`color_probe`] of them, converted as
/// their pixels were) and draws each stroke layer again in its cache's format, so the pixels are
/// what the converted strokes draw, overlaps included, and stay so when they are drawn again.
pub(crate) fn apply_color_probe(layers: &mut [Layer], probe: &Surface) {
    let fmt = probe.format();
    let nc = fmt.mode.color_channels();
    let mut i = 0;
    crate::image_cmds::for_each_layer(layers, &mut |l| {
        let LayerContent::Strokes(st) = &mut l.content else { return };
        if st.strokes.is_empty() {
            return;
        }
        for stroke in Arc::make_mut(&mut st.strokes).iter_mut() {
            let px = probe.pixel(i % PROBE_ROW, i / PROBE_ROW);
            let mut c = [0.0f32; 4];
            c.iter_mut().zip(px.iter().take(nc)).for_each(|(o, v)| *o = *v);
            stroke.color = Color { mode: fmt.mode, c, alpha: stroke.color.alpha };
            i += 1;
        }
        let format = st.cache.format();
        refresh(st, format);
    });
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
    if !stroke.parts_valid() {
        return Some("a stroke's parts must start at increasing points inside the stroke");
    }
    None
}

/// Adds `strokes` (a stroke and its Symmetry copies) on top of stroke layer `id`'s strokes and
/// draws them, as one history step named `label`: the tiles they reach, or the whole layer when its
/// pixels are in another format than the document's. Returns the area the strokes cover, which is
/// the only part that changed unless the whole layer was drawn again.
pub fn add_strokes(s: &mut Session, id: LayerId, strokes: Vec<VectorStroke>, label: &str) -> Result<Rect> {
    if let Some(why) = strokes.iter().find_map(stroke_refusal) {
        return Err(EngineError::Other(why.into()));
    }
    s.edit(label, |doc, _| {
        let format = doc.pixel_format();
        let locks = doc.effective_locks(id);
        if locks.all || locks.pixels {
            return Err(EngineError::Other("the stroke layer's pixels are locked".into()));
        }
        // A stroke adds coverage where the layer is clear, which Lock Transparent Pixels forbids;
        // a stroke can't be cut to the pixels already there and stay a path, so say so.
        if locks.transparency {
            return Err(EngineError::Other(
                "a stroke layer can't take strokes while its transparent pixels are locked; unlock Lock Transparent Pixels, or rasterize the layer (Layer › Rasterize › Layer) to paint only where it has pixels".into(),
            ));
        }
        let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
        let LayerContent::Strokes(st) = &mut l.content else {
            return Err(EngineError::Other(format!("layer {} is not a stroke layer", id.0)));
        };
        let area = strokes.iter().filter_map(photocraft_vector::strokes::stroke_bounds).fold(Rect::EMPTY, |a, b| a.union(&b));
        // The tiles drawn now are kept: refuse strokes whose pixels would pass Memory Usage,
        // before drawing any of them. The tiles the strokes reach are what is drawn, unless the
        // layer's pixels are in another format (a mode change), when every stroke is drawn anew.
        let budget = crate::transform_cmds::active_budget();
        let redraws_all = st.cache.format() != format;
        let drawn: Vec<VectorStroke> = if redraws_all { st.strokes.iter().chain(&strokes).cloned().collect() } else { strokes.clone() };
        if photocraft_vector::strokes::tile_count_within(&drawn, tiles_in(budget, format)).is_none() {
            return Err(EngineError::Other(format!(
                "the stroke is too large to draw: its pixels would take more than the {} MB Memory Usage allows (Preferences › Performance); make it smaller or narrower",
                budget >> 20
            )));
        }
        Arc::make_mut(&mut st.strokes).extend(strokes.iter().cloned());
        if redraws_all {
            refresh(st, format);
        } else {
            photocraft_vector::strokes::render_added_strokes(st, &strokes);
        }
        Ok(area)
    })
}

/// `layer.new.strokeLayer` is greyed in every colour mode that refuses it
/// ([`crate::new_layer::mode_refusal`]), not only in Indexed Color as Layer › New › Layer is.
pub(crate) fn new_stroke_layer_enabled(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    match crate::new_layer::mode_refusal(d.doc.mode) {
        Some(why) => Err(why.replace("New Layer", "New Stroke Layer")),
        None => Ok(()),
    }
}

/// The pixels a redraw of every stroke of `layer` covers: what a transform or geometry change that
/// draws the strokes again must price, whatever part of the layer a selection holds.
pub fn redraw_bounds(layer: &StrokeLayer) -> Rect {
    photocraft_vector::strokes::strokes_bounds(layer).unwrap_or(Rect::EMPTY)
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
