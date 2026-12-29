//! Edit › Free Transform / Transform: projective transforms of layers (and the selection).

use photocraft_algo::transform::{
    Homography, Interp, WARP_REACH, warp_output_clipped, warp_output_size, warp_smart_cache, warp_surface_in_canvas_with, warp_surface_with,
};
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::text::{Orientation, TextShape};
use photocraft_doc::{Document, Layer, LayerContent, LayerId, Locks, SmartObject};
use photocraft_geom::{Affine, Point, Rect};
use photocraft_raster::{Interrupt, Surface};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

fn has_layer(s: &Session) -> std::result::Result<(), String> {
    s.active().and_then(|d| d.active_layer).map(|_| ()).ok_or_else(|| "no active layer".into())
}

/// The History step name of a shape-tool bounding box scale (`edit.transform`, `path.transform` `stepName`), and of a
/// drag of a live line's end or side (`shape.edit` `stepName`).
pub const TRANSFORM_PATH: &str = "Transform Path";
pub(crate) const TRANSFORM_AGAIN: &str = "Transform Again";

/// The History step names of Edit › Transform's flips and rotations (`edit.transform` `stepName`).
pub const FLIP_HORIZONTAL: &str = "Flip Horizontal";
pub const FLIP_VERTICAL: &str = "Flip Vertical";
pub const ROTATE: &str = "Rotate";

const STEP_NAMES: [&str; 5] = [TRANSFORM_PATH, TRANSFORM_AGAIN, FLIP_HORIZONTAL, FLIP_VERTICAL, ROTATE];

fn bad(msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: "edit.transform".into(), msg: msg.into() }
}

/// Edit › Transform's flips and rotations: one-shot transforms that take a `"target"` and a `"layer"`.
pub(crate) const PRESETS: [&str; 5] =
    ["edit.transform.rotate180", "edit.transform.rotate90Cw", "edit.transform.rotate90Ccw", "edit.transform.flipHorizontal", "edit.transform.flipVertical"];

/// Free Transform's and the presets' `"target"` and `"layer"`, checked before anything runs (#26493): a target
/// that is none of the ones they know (`"mask "`, `5`, `{"foo":1}`) would read as the layer's pixels and turn
/// them, and a layer the document doesn't have would fail later as an internal error.
pub(crate) fn check_params(s: &Session, id: &str, p: &Value) -> Result<()> {
    if id != "edit.transform" && !PRESETS.contains(&id) {
        return Ok(());
    }
    let bad = |msg: String| EngineError::BadParams { cmd: id.to_string(), msg };
    // Geometric commands handle colour targets through the shared resolver. Only presets
    // dispatch vector masks to the path transform.
    let preset = id != "edit.transform";
    let known = match p.get("target") {
        None | Some(Value::Null) => true,
        Some(Value::String(t)) => matches!(t.as_str(), "pixels" | "mask" | "filterMask" | "quickMask") || (preset && t == "vectorMask"),
        Some(Value::Object(o)) if o.len() == 1 => match o.iter().next() {
            Some((key, v)) if key == "channel" => v.as_u64().is_some_and(|i| usize::try_from(i).is_ok()),
            // A colour channel target (`{"color":i}`, `{"colors":[…]}`), checked as such where it is resolved.
            Some((key, _)) => matches!(key.as_str(), "color" | "colors"),
            None => false,
        },
        _ => false,
    };
    if !known {
        let got = p.get("target").map(Value::to_string).unwrap_or_default();
        let known =
            if preset { "\"pixels\", \"mask\", \"vectorMask\", \"filterMask\", \"quickMask\"" } else { "\"pixels\", \"mask\", \"filterMask\", \"quickMask\"" };
        return Err(bad(format!("`target` must be {known}, {{\"channel\": i}}, {{\"color\": i}} or {{\"colors\": [i, …]}}, got {got}")));
    }
    let Some(st) = s.active() else { return Ok(()) };
    match crate::commands::explicit_layer(s, p) {
        Ok(Some(layer)) if st.doc.layer(layer).is_none() => Err(bad(format!("no layer {}", layer.0))),
        Err(EngineError::Other(msg)) => Err(bad(msg)),
        other => other.map(|_| ()),
    }
}

/// The menu's reason for greying Edit › Transform on a hidden pixel layer or smart object (#25418, #28115).
pub const HIDDEN_LAYER: &str = "This command is unavailable because the target layer is hidden.";

/// Whether Edit › Transform is greyed on `layer` for being hidden: a pixel layer or a smart object. Type, shape, fill
/// and group layers, and a layer only its group hides, were not measured and keep transforming.
pub fn hidden_blocks_transform(layer: &Layer) -> bool {
    !layer.visible && matches!(layer.content, LayerContent::Raster(_) | LayerContent::Smart(_))
}

/// A flip or rotation of a hidden pixel layer or smart object (#25418, #28115), or of a smart object locked in place
/// (#25417), is refused before it runs: the menu greys Edit › Transform for them, and a script or agent is refused the
/// same way (#26504), as a disabled command. As the menu's rules: a targeted alpha channel or the Quick Mask turns instead
/// of the layer, and with several layers selected (none named) neither applies. The layer's masks, vector mask and
/// colour channels belong to it and are refused with it, as in the reference. Transform Again, greyed by the same
/// rule, is refused the same way. Warp can edit a document channel independently of the layer.
/// A Warp box opened while the layer was shown still commits ([`Session::committing_warp_box`]).
pub(crate) fn admit_greyed_transform(s: &Session, id: &str, p: &Value) -> Result<()> {
    if id == "edit.transform.warp" {
        let p = crate::channel_transform::command_params(s, id, p)?;
        if crate::channel_cmds::is_channel_target(&p) {
            return Ok(());
        }
        let layer = crate::commands::layer_param(s, &p).ok().and_then(|l| s.active()?.doc.layer(l));
        return match layer {
            Some(layer) if !s.committing_warp_box && hidden_blocks_transform(layer) => Err(EngineError::Disabled(id.to_string(), HIDDEN_LAYER.into())),
            _ => Ok(()),
        };
    }
    let again = id == "edit.transform.again";
    if !again && !PRESETS.contains(&id) {
        return Ok(());
    }
    let Some(st) = s.active() else { return Ok(()) };
    // Transform Again takes no params: it moves the selected layers, or the panel's alpha channel or Quick Mask.
    let p = if again { crate::channel_transform::params(s, &Value::Null)? } else { crate::channel_transform::command_params(s, id, p)? };
    let p = crate::channel_transform::transform_target(s, p)?;
    if crate::channel_cmds::is_channel_target(&p) {
        return Ok(());
    }
    let named = crate::commands::explicit_layer(s, &p)?;
    if named.is_none() && st.selected_layers().len() > 1 {
        return Ok(());
    }
    let Some(layer) = named.or(st.active_layer).and_then(|l| st.doc.layer(l)) else { return Ok(()) };
    if hidden_blocks_transform(layer) {
        return Err(EngineError::Disabled(id.to_string(), HIDDEN_LAYER.into()));
    }
    if !matches!(layer.content, LayerContent::Smart(_)) {
        return Ok(());
    }
    let locked = if p["target"] == "mask" {
        lone_target(&st.doc, Some(layer.id), &p).is_ok() && crate::channel_transform::check_locks(&st.doc, Some(layer.id), &p).is_err()
    } else {
        p["target"] != "vectorMask" && locked_for_transform(&st.doc, layer.id)
    };
    if locked {
        return Err(EngineError::Disabled(id.to_string(), format!("layer \"{}\" is locked", layer.name)));
    }
    Ok(())
}

/// Layers a transform moves as a whole, even with a selection: groups, and the kinds that keep the
/// transform instead of pixels (type, shapes, smart objects), and generative layers, which move
/// every variation as a smart object moves its source (#17243). Only pixel layers move just the
/// selected pixels.
pub fn moves_whole(layer: &Layer) -> bool {
    matches!(layer.content, LayerContent::Group(_) | LayerContent::Text(_) | LayerContent::Shape(_) | LayerContent::Smart(_)) || layer.generative.is_some()
}

/// Does a transform of `layer` move editable type: a type layer, or a group holding one at any
/// depth? Type keeps its transform, which is affine, so Distort and Perspective refuse it (#6069).
pub fn holds_type(layer: &Layer) -> bool {
    matches!(layer.content, LayerContent::Text(_)) || layer.children().is_some_and(|children| children.iter().any(holds_type))
}

/// Does a transform of the layers `ids` take the selection outline along? Only when one of them
/// moves just its selected pixels: layers that [move whole](moves_whole) leave the selection where
/// it is, as the reference application's Free Transform of a shape does (#21860).
pub fn carries_selection(doc: &Document, ids: &[LayerId]) -> bool {
    ids.iter().any(|&id| doc.layer(id).is_some_and(|l| !moves_whole(l)))
}

/// Document-space bounds a transform of `layer` starts from (what Free Transform frames): the
/// content within the selection, or all of it for a layer that [`moves_whole`] (#2630).
/// Content scans are cached per tile: snapping asks for every layer's bounds per Move drag.
pub fn transform_bounds(doc: &Document, layer: &Layer) -> Rect {
    let content = whole_layer_bounds(doc, layer);
    match &doc.selection {
        Some(sel) if !moves_whole(layer) => content.intersect(&sel.content_bounds()),
        _ => content,
    }
}

/// The box Free Transform opens on `layer`, and the Move tool's transform controls show (#5297).
/// With a selection that limits the transform it is the selection's own bounds, as in Photoshop:
/// the box and the marching ants are one rectangle, however little of the selection the layer
/// fills. Empty, like [`transform_bounds`], when the selection holds none of the layer.
/// A single point type layer frames its text box instead ([`point_type_frame`], #20036).
pub fn transform_frame(doc: &Document, layer: &Layer) -> Rect {
    point_type_frame(doc, layer).unwrap_or_else(|| content_frame(doc, layer))
}

/// [`transform_frame`] from the layer's content, which a point type layer's text box is not: the
/// frame of each of several layers (#20036). The layer mask does not cut it: linked, unlinked,
/// feathered or hiding the whole layer, the box holds the hidden pixels too, as measured in the
/// reference application (#28490).
pub fn content_frame(doc: &Document, layer: &Layer) -> Rect {
    let b = transform_bounds(doc, layer);
    if moves_whole(layer) { b } else { framed_by_selection(doc, b) }
}

/// What the frame commands size from: [`content_frame`] cut to what the layer's mask shows. The
/// reference application's Frame from Layers sizes the frame by the shown part, unlike its
/// transform box (#28490).
pub fn shown_frame(doc: &Document, layer: &Layer) -> Rect {
    let b = shown_through_mask(layer, transform_bounds(doc, layer));
    if moves_whole(layer) { b } else { framed_by_selection(doc, b) }
}

/// `bounds` cut to where the layer's own mask shows it. Only a linked mask, which moves with what
/// it masks, and only an enabled one at full density (below it the hidden pixels show through). A
/// smart object keeps its placed bounds and a frame its geometry. Unchanged when the mask hides
/// all of `bounds`, so the frame still gets a size.
fn shown_through_mask(layer: &Layer, bounds: Rect) -> Rect {
    if layer.frame.is_some() || matches!(layer.content, LayerContent::Smart(_)) || bounds.is_empty() {
        return bounds;
    }
    let Some(m) = layer.mask.as_ref().filter(|m| m.enabled && m.linked && m.density >= 1.0) else { return bounds };
    // A feathered mask shows its layer up to the blur's reach past its painted pixels.
    let sigma = photocraft_vector::feather::feather_sigma(m.feather);
    let grow = |r: Rect| if sigma > 0.0 { photocraft_vector::feather::grow(r, sigma) } else { r };
    match photocraft_compose::bounds::nonzero_bounds(&m.surface, grow(bounds)) {
        Some(shown) => match grow(shown).intersect(&bounds) {
            r if r.is_empty() => bounds,
            r => r,
        },
        None => bounds,
    }
}

/// The text box Free Transform frames on a lone point type layer, as in Photoshop (#20036): from
/// the origin's x to the end of the advance width and from the line's top to its bottom
/// ([`photocraft_text::TextLayout::type_box`], #20136), through the layer's matrix, each side on
/// the nearest pixel so none is more than half a pixel from the measured box. A matrix that keeps
/// the box axis-aligned counts: a scale or mirror, and the half and quarter turns the flip and
/// rotate presets leave, so repeating a preset turns about the same box. `None` (the content's
/// frame) for what was not measured: several lines, vertical, warped, rotated or skewed type, and
/// a layer with a frame.
fn point_type_frame(doc: &Document, layer: &Layer) -> Option<Rect> {
    rounded_point_box(point_type_box(doc, layer)?)
}

/// What Move can reuse across repaints. Only a measured text box is independent
/// of the layer's current rendered pixels.
#[derive(Clone, Copy)]
pub enum PointTypeFrame {
    Measured(Rect),
    Ink,
}

/// Defer while the font scan or a render owns the engine. For unsupported
/// layouts remember to read the ink bounds, even when the ink is still empty.
pub fn try_point_type_frame(doc: &Document, layer: &Layer, glyph_protection: bool) -> Option<PointTypeFrame> {
    let Some(t) = plain_point_type(layer) else { return Some(PointTypeFrame::Ink) };
    let mut engine = match photocraft_text::try_shared()?.try_lock() {
        Ok(engine) => engine,
        Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => return None,
    };
    let layout = point_layout_for_policy(&mut engine, t, doc.resolution_dpi, glyph_protection)?;
    drop(engine);
    Some(measured_point_box(t, layout).and_then(rounded_point_box).map_or(PointTypeFrame::Ink, PointTypeFrame::Measured))
}

// At startup the font scan can finish before the preference worker runs.
// Check under the layout lock so the measurement matches the caller's cache key.
fn point_layout_for_policy(
    engine: &mut photocraft_text::TextEngine,
    text: &photocraft_doc::TextLayer,
    dpi: f32,
    glyph_protection: bool,
) -> Option<photocraft_text::TextLayout> {
    (engine.fonts.missing_glyph_protection() == glyph_protection).then(|| engine.layout(text, dpi))
}

fn rounded_point_box([x0, y0, x1, y1]: [f64; 4]) -> Option<Rect> {
    // Tiny type still gets a box a pixel wide and high.
    let (left, top) = (x0.round(), y0.round());
    let r = [left, top, x1.round().max(left + 1.0), y1.round().max(top + 1.0)];
    if !r.iter().all(|v| v.is_finite() && v.abs() < f64::from(i32::MAX / 2)) {
        return None;
    }
    let r = Rect::new(r[0] as i32, r[1] as i32, r[2] as i32, r[3] as i32);
    (!r.is_empty()).then_some(r)
}

/// [`point_type_frame`] before it is rounded to whole pixels: `[x0, y0, x1, y1]`.
fn point_type_box(doc: &Document, layer: &Layer) -> Option<[f64; 4]> {
    let t = plain_point_type(layer)?;
    let layout = photocraft_text::shared().lock().unwrap_or_else(std::sync::PoisonError::into_inner).layout(t, doc.resolution_dpi);
    measured_point_box(t, layout)
}

fn plain_point_type(layer: &Layer) -> Option<&photocraft_doc::TextLayer> {
    let LayerContent::Text(t) = &layer.content else { return None };
    let [a, b, c, d, _, _] = t.transform.m;
    let upright = b == 0.0 && c == 0.0 && a != 0.0 && d != 0.0;
    let quarter_turn = a == 0.0 && d == 0.0 && b != 0.0 && c != 0.0;
    let plain = matches!(t.shape, photocraft_doc::text::TextShape::Point)
        && t.orientation == photocraft_doc::text::Orientation::Horizontal
        && t.warp.is_none()
        && layer.frame.is_none()
        && (upright || quarter_turn);
    (plain && !t.text.is_empty()).then_some(t)
}

fn measured_point_box(t: &photocraft_doc::TextLayer, layout: photocraft_text::TextLayout) -> Option<[f64; 4]> {
    let [a, b, c, d, e, f] = t.transform.m;
    let [x0, y0, x1, y1] = layout.type_box()?.map(f64::from);
    // Two opposite corners fix the box: the matrix keeps its sides on the axes.
    let map = |x: f64, y: f64| (a * x + c * y + e, b * x + d * y + f);
    let ((px, py), (qx, qy)) = (map(x0, y0), map(x1, y1));
    Some([px.min(qx), py.min(qy), px.max(qx), py.max(qy)])
}

/// The centre of the text box of a lone point type layer ([`point_type_frame`]), not rounded to
/// pixels: a turn about it leaves it where it is, so a preset repeated on the layer turns about
/// the same point each time, which the rounded frame's centre (it moves with the rounding) doesn't.
pub fn lone_point_type_centre(doc: &Document, ids: &[LayerId]) -> Option<(f64, f64)> {
    let [id] = ids else { return None };
    let [x0, y0, x1, y1] = point_type_box(doc, doc.layer(*id)?)?;
    Some(((x0 + x1) / 2.0, (y0 + y1) / 2.0))
}

/// The text box ([`point_type_frame`]) when `ids` is a lone point type layer.
fn lone_point_type_frame(doc: &Document, ids: &[LayerId]) -> Option<Rect> {
    match ids {
        [id] => point_type_frame(doc, doc.layer(*id)?),
        _ => None,
    }
}

/// `bounds` (what a selection left of a transform's content), or the selection's own bounds.
fn framed_by_selection(doc: &Document, bounds: Rect) -> Rect {
    match &doc.selection {
        Some(sel) if !bounds.is_empty() => sel.content_bounds(),
        _ => bounds,
    }
}

/// Document-space content bounds before selection clipping.
/// A group includes every descendant without clipping raster children to the selection.
pub fn whole_layer_bounds(doc: &Document, layer: &Layer) -> Rect {
    if let Some(f) = &layer.frame {
        return f.bounds();
    }
    let content = match &layer.content {
        LayerContent::Group(g) => g.children.iter().map(|c| whole_layer_bounds(doc, c)).fold(Rect::EMPTY, |a, b| a.union(&b)),
        LayerContent::Shape(sh) => photocraft_compose::shape_transform_frame(sh, doc),
        // The pixels it shows: the Eraser leaves its colour in pixels at alpha 0 (#15494).
        LayerContent::Raster(s) => painted_bounds::painted_bounds(s),
        _ => layer.surface().map_or(Rect::EMPTY, photocraft_compose::bounds::content_bounds),
    };
    if !content.is_empty() {
        return content;
    }
    let Some(mask) = &layer.mask else { return Rect::EMPTY };
    let bounds = photocraft_compose::bounds::content_bounds(&mask.surface);
    // A uniform linked mask on an adjustment has no painted bounds. Its
    // linked vector path still moves and can supply the transform frame.
    if bounds.is_empty()
        && mask.linked
        && matches!(layer.content, LayerContent::Adjustment(_))
        && let Some(vector) = layer.vector_mask.as_ref().filter(|v| v.linked)
        && let Some((x0, y0, x1, y1)) = vector.path.control_bounds()
        && [x0, y0, x1, y1].iter().all(|v| v.is_finite() && v.abs() <= f64::from(1 << 28))
    {
        return Rect::new(x0.floor() as i32, y0.floor() as i32, x1.ceil() as i32, y1.ceil() as i32);
    }
    bounds
}

/// Warp a surface whose pixels outside the content read as `default` (masks, selections):
/// warp the content with alpha, then flatten back onto the default value.
pub fn warp_gray(s: &Surface, h: &Homography, interp: Interp) -> Result<Surface> {
    warp_gray_with(s, h, interp, &Interrupt::NONE)
}

fn check_cancelled(ctl: &Interrupt) -> Result<()> {
    if ctl.cancelled() { Err(EngineError::Cancelled) } else { Ok(()) }
}

pub(crate) fn warp_gray_with(s: &Surface, h: &Homography, interp: Interp, ctl: &Interrupt) -> Result<Surface> {
    warp_gray_in(s, h, interp, None, ctl)
}

/// [`warp_gray`] whose downscale repeats `canvas`'s edge, when given, instead of fading to the
/// default, as the pixels it masks do (Convert to Layers, #16932).
fn warp_gray_in(s: &Surface, h: &Homography, interp: Interp, canvas: Option<Rect>, ctl: &Interrupt) -> Result<Surface> {
    check_cancelled(ctl)?;
    let default = s.default_pixel().first().copied().unwrap_or(0.0);
    let fmt = s.format();
    let src = s.content_bounds();
    let mut out = Surface::with_default(fmt, &[default]);
    if src.is_empty() {
        return Ok(out);
    }
    // Content-only copy (default 0 + alpha) so the "outside" is transparent during the warp.
    let with_alpha = PixelFormat::new(fmt.mode, fmt.sample, true);
    let mut tmp = Surface::new(with_alpha);
    let v = crate::allocation::read_region(s, src, "transforming a mask or channel")?;
    let mut lifted =
        crate::allocation::filled(v.len().checked_mul(2).ok_or_else(|| bad("the mask is too large to transform"))?, 0.0, "transforming a mask or channel")?;
    let (lifted_pairs, _) = lifted.as_chunks_mut::<2>();
    for (g, px) in v.iter().zip(lifted_pairs) {
        px.copy_from_slice(&[*g, 1.0]);
    }
    tmp.try_write_region(src, &lifted)?;
    check_cancelled(ctl)?;
    let w = match canvas {
        // Onto whole pixels (Convert to Layers): nothing past the mask's own box, as the pixels it masks.
        Some(canvas) if photocraft_algo::warp::snapped_placement(canvas, h, interp).is_some() => {
            Some(photocraft_algo::warp::warp_in_box(&tmp, src, h, interp, canvas)?)
        }
        Some(canvas) => warp_surface_in_canvas_with(&tmp, src, h, interp, canvas, ctl)?,
        None => warp_surface_with(&tmp, src, h, interp, ctl)?,
    }
    .ok_or(EngineError::Cancelled)?;
    // Certify the actual bilinear output of an integral move of a proven rectangle.
    let preserve_proof = interp == Interp::Bilinear
        && matches!(h.0, [1.0, 0.0, dx, 0.0, 1.0, dy, 0.0, 0.0, 1.0] if dx.fract() == 0.0 && dy.fract() == 0.0)
        && s.readable_solid_selection().is_some()
        && default == 0.0;
    // Clear the old content region, then composite the warped content over it. These are written as
    // two sparse regions rather than one dense `src ∪ warped` block: a transform that moves the
    // content far away (e.g. a huge translation) would otherwise allocate a buffer spanning both and
    // hang/OOM. `Surface` is tile-sparse, so distant regions cost only their own tiles.
    // The proof path starts with an empty zero-default surface, so it needs no old-area write.
    if !preserve_proof {
        let old_len = (src.width() as usize).checked_mul(src.height() as usize).ok_or_else(|| bad("the mask is too large to transform"))?;
        let old = crate::allocation::filled(old_len, default, "transforming a mask or channel")?;
        out.try_write_region(src, &old)?;
    }
    let b = w.content_bounds();
    if !b.is_empty() {
        let px = crate::allocation::read_region(&w, b, "flattening a transformed mask or channel")?;
        let mut flat = crate::allocation::filled(px.len() / 2, 0.0, "flattening a transformed mask or channel")?;
        for (p, f) in px.as_chunks::<2>().0.iter().zip(&mut flat) {
            *f = p[0] * p[1] + default * (1.0 - p[1]);
        }
        // A certified solid output contains no all-default tiles to prune.
        if preserve_proof && out.try_write_solid_selection(b, &flat)? {
            check_cancelled(ctl)?;
            return Ok(out);
        }
        out.try_write_region(b, &flat)?;
    }
    out.prune();
    check_cancelled(ctl)?;
    Ok(out)
}

/// Split a single-channel surface whose outside reads as its default (a mask, a channel) by a
/// selection: (the selected values as grey + alpha = selection, the surface with the selected
/// values replaced by the default). `None` for surfaces that aren't a single grey channel.
pub fn split_gray_selected(s: &Surface, sel: &Surface) -> Result<Option<(Surface, Surface)>> {
    split_gray_selected_with(s, sel, Some(s.default_pixel().first().copied().unwrap_or(0.0)), &Interrupt::NONE)
}

fn split_gray_selected_with(s: &Surface, sel: &Surface, cut_fill: Option<f32>, ctl: &Interrupt) -> Result<Option<(Surface, Surface)>> {
    check_cancelled(ctl)?;
    let fmt = s.format();
    if fmt.alpha || fmt.channels() != 1 {
        return Ok(None);
    }
    let mut rest = s.clone();
    let mut lifted = Surface::new(PixelFormat::new(fmt.mode, fmt.sample, true));
    // Everything selected moves, including default-valued parts outside the painted content, so
    // the moved region stays aligned with the moved pixels.
    let area = sel.content_bounds();
    if area.is_empty() {
        return Ok(Some((lifted, rest)));
    }
    let v = crate::allocation::read_region(s, area, "transforming a selected mask or channel")?;
    let w = area.width() as usize;
    let mut lp = crate::allocation::capacity(
        v.len().checked_mul(2).ok_or_else(|| bad("the selected mask is too large to transform"))?,
        "transforming a selected mask or channel",
    )?;
    let mut rest_pixels = cut_fill.map(|_| crate::allocation::capacity(v.len(), "transforming a selected mask or channel")).transpose()?;
    for (i, g) in v.iter().enumerate() {
        if i % w == 0 {
            check_cancelled(ctl)?;
        }
        let (x, y) = (area.x0 + (i % w) as i32, area.y0 + (i / w) as i32);
        let k = sel.sample_channel(x, y, 0);
        lp.extend([*g, k]);
        if let (Some(rest), Some(fill)) = (&mut rest_pixels, cut_fill) {
            rest.push(covered_value(*g, fill, k));
        }
    }
    lifted.try_write_region(area, &lp)?;
    lifted.prune();
    if let Some(rest_pixels) = rest_pixels {
        rest.try_write_region(area, &rest_pixels)?;
        rest.prune();
    }
    Ok(Some((lifted, rest)))
}

/// [`warp_gray`] limited to a selection. Colour components supply their native background fill.
fn warp_gray_selected_with(s: &Surface, sel: &Surface, h: &Homography, interp: Interp, fill: f32, ctl: &Interrupt) -> Result<Surface> {
    place_gray_selection(
        s,
        sel,
        &|lifted, src| warp_surface_with(lifted, src, h, interp, ctl)?.ok_or(EngineError::Cancelled),
        &|s| warp_gray_with(s, h, interp, ctl),
        Some(fill),
        ctl,
    )
}

/// Warp a selected grayscale patch using the supplied geometry: `warp` moves the lifted grey + alpha values
/// (given their bounds), `whole` moves `s` when it isn't a single grey channel.
pub(crate) fn move_gray_selected_with(
    s: &Surface,
    sel: &Surface,
    warp: &dyn Fn(&Surface, Rect) -> Result<Surface>,
    whole: &dyn Fn(&Surface) -> Result<Surface>,
    ctl: &Interrupt,
) -> Result<Surface> {
    place_gray_selection(s, sel, warp, whole, Some(s.default_pixel().first().copied().unwrap_or(0.0)), ctl)
}

/// Move covered samples. Fill the cut with `cut_fill`, or retain the source when it is `None`.
pub(crate) fn place_gray_selection(
    s: &Surface,
    sel: &Surface,
    warp: &dyn Fn(&Surface, Rect) -> Result<Surface>,
    whole: &dyn Fn(&Surface) -> Result<Surface>,
    cut_fill: Option<f32>,
    ctl: &Interrupt,
) -> Result<Surface> {
    let Some((lifted, out)) = split_gray_selected_with(s, sel, cut_fill, ctl)? else { return whole(s) };
    lay_moved(out, &lifted, warp, ctl)
}

/// A lone mask or channel as Free Transform leaves it, for the live preview of the box: `rest`
/// with `lifted` moved through `h` laid over it (both from [`split_gray_selected`]). Refused
/// past the transform budget, as the commit is, and stopped with [`EngineError::Cancelled`] once
/// `cancel` says so (the box closed while a worker built its frame).
pub fn moved_gray(rest: &Surface, lifted: &Surface, h: &Homography, interp: Interp, cancel: &(dyn Fn() -> bool + Sync)) -> Result<Surface> {
    check_budget(lifted.content_bounds(), h, "mask or channel", rest.format())?;
    let ignore = |_: f32| {};
    let ctl = Interrupt::new(cancel, &ignore);
    lay_moved(rest.clone(), lifted, &|l, src| warp_surface_with(l, src, h, interp, &ctl)?.ok_or(EngineError::Cancelled), &ctl)
}

/// `out` with the grey + alpha values of `lifted`, moved by `warp`, laid over it.
fn lay_moved(mut out: Surface, lifted: &Surface, warp: &dyn Fn(&Surface, Rect) -> Result<Surface>, ctl: &Interrupt) -> Result<Surface> {
    let src = lifted.content_bounds();
    if src.is_empty() {
        return Ok(out);
    }
    let w = warp(lifted, src)?;
    let b = w.content_bounds();
    if !b.is_empty() {
        let moved = crate::allocation::read_region(&w, b, "compositing transformed mask pixels")?;
        let under = crate::allocation::read_region(&out, b, "compositing transformed mask pixels")?;
        let mut flat = crate::allocation::filled(under.len(), 0.0, "compositing transformed mask pixels")?;
        for (i, (p, u)) in moved.as_chunks::<2>().0.iter().zip(&under).enumerate() {
            if i % b.width() as usize == 0 {
                check_cancelled(ctl)?;
            }
            flat[i] = covered_value(*u, p[0], p[1]);
        }
        out.try_write_region(b, &flat)?;
    }
    out.prune();
    check_cancelled(ctl)?;
    Ok(out)
}

// A fully covered sample keeps its native value, even over an HDR NaN or infinity.
// Zero coverage leaves the original alone without multiplying the unused sample by zero.
fn covered_value(under: f32, over: f32, coverage: f32) -> f32 {
    if coverage <= 0.0 {
        under
    } else if coverage >= 1.0 {
        over
    } else {
        over * coverage + under * (1.0 - coverage)
    }
}

/// The surface Free Transform moves by itself when the params target one (`"target"`): an
/// unlinked layer mask, a targeted mask limited by a selection or on an adjustment layer (which
/// has no pixels of its own), an alpha channel or the Quick Mask. `None` means the layer, with its
/// linked masks (a targeted *linked* mask without a selection moves together with its layer, as in
/// Photoshop).
pub fn lone_target<'a>(doc: &'a Document, layer: Option<LayerId>, p: &Value) -> Result<Option<&'a Surface>> {
    use crate::channel_cmds::Target;
    let surface = match crate::channel_cmds::target_of(p) {
        Target::Pixels => Ok(None),
        Target::Mask => {
            let id = layer.ok_or_else(|| EngineError::Other("no active layer".into()))?;
            let l = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
            let m = l.mask.as_ref().ok_or_else(|| EngineError::Other("layer has no mask".into()))?;
            // An adjustment layer linked to others moves its whole link group, as any linked layer does (#11217),
            // and its mask keeps moving with a linked vector mask unless a selection limits the transform to the mask.
            let adjustment =
                || matches!(l.content, LayerContent::Adjustment(_)) && !l.vector_mask.as_ref().is_some_and(|v| v.linked) && box_targets(doc, &[id]) == [id];
            let alone = !m.linked || doc.selection.is_some() || adjustment();
            Ok(alone.then_some(&m.surface))
        }
        // A filter mask is not transformed on its own: the smart object transforms, as in Photoshop.
        Target::FilterMask => Ok(None),
        Target::Alpha(i) => doc
            .channels
            .get(i)
            .map(|c| Some(&c.surface))
            .ok_or_else(|| EngineError::Other(format!("no alpha channel {i} (document has {})", doc.channels.len()))),
        Target::QuickMask => doc.quick_mask.as_ref().map(|c| Some(&c.surface)).ok_or_else(|| EngineError::Other("not in Quick Mask mode".into())),
    }?;
    if surface.is_some_and(|s| s.format().alpha || s.format().channels() != 1) {
        return Err(bad("a mask or channel transform requires one component without alpha"));
    }
    Ok(surface)
}

/// [`lone_target`] of a command on `named`, or on the layer selection without one: several selected layers
/// transform together, so the active layer's *linked* mask is no target of its own then.
pub fn selection_lone_target<'a>(st: &'a crate::DocState, named: Option<LayerId>, p: &Value) -> Result<Option<&'a Surface>> {
    let layer = named.or(st.active_layer);
    let linked = || layer.and_then(|id| st.doc.layer(id)).and_then(|l| l.mask.as_ref()).is_some_and(|m| m.linked);
    if named.is_none() && st.selected_layers().len() > 1 && crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Mask && linked() {
        return Ok(None);
    }
    lone_target(&st.doc, layer, p)
}

/// The frame Free Transform starts from on a lone target: its painted content (the whole canvas
/// when nothing is painted), within the selection. A selection over nothing but default-valued pixels
/// still moves them, so it frames what it selects of the canvas.
pub fn target_bounds(doc: &Document, surf: &Surface) -> Rect {
    let content = surf.content_bounds();
    let content = if content.is_empty() { doc.bounds() } else { content };
    match &doc.selection {
        Some(sel) => {
            let selected = sel.content_bounds();
            let painted = content.intersect(&selected);
            if painted.is_empty() { doc.bounds().intersect(&selected) } else { painted }
        }
        None => content,
    }
}

/// The box Free Transform opens on a lone target: like [`transform_frame`], the selection's own
/// bounds when there is one (#5297).
pub fn target_frame(doc: &Document, surf: &Surface) -> Rect {
    framed_by_selection(doc, target_bounds(doc, surf))
}

/// The locks `id` inherits from the groups around it.
pub(crate) fn group_locks(doc: &Document, id: LayerId) -> Locks {
    doc.path_of(id).and_then(|p| Some(doc.locks_at(p.split_last()?.1))).unwrap_or_default()
}

/// The locks a transform of `l` meets: its own and `group`'s (those it inherits). The Background's
/// position lock doesn't count: it becomes a normal layer first, or only its selected pixels move.
pub(crate) fn transform_locks(l: &Layer, group: Locks, background: bool) -> Locks {
    let mut own = l.locks;
    if background {
        own.position = false;
        own.transparency = false;
    }
    own.union(group)
}

/// Do `locks` stop a transform or warp of `l`? Lock all always does. A pixel layer that a selection limits
/// (`selected`) keeps its place and gets its pixels changed, so there Lock image pixels stops it and Lock
/// position doesn't; everything else moves whole, so Lock position does (#28136, measured). A selection on a
/// fill or adjustment layer wasn't measured and counts as moving whole. A linked vector mask has no selected
/// part: its path moves whole whatever is selected, so a layer that has one doesn't keep its place and Lock
/// position stops it as well (a pixel layer with one is stopped by either lock).
pub(crate) fn locks_refuse(locks: Locks, l: &Layer, selected: bool) -> bool {
    let part = selected && matches!(l.content, LayerContent::Raster(_)) && !moves_whole(l);
    let path_moves = l.vector_mask.as_ref().is_some_and(|vm| vm.linked);
    locks.all || (part && locks.pixels) || ((!part || path_moves) && locks.position)
}

/// Would a transform of the layer `id` be refused because it, a group around it, or (for a group)
/// a layer inside it is locked ([`locks_refuse`])? The same rule [`transform_layer`] applies at commit,
/// so Free Transform can refuse before its box opens, as Photoshop does.
pub fn locked_for_transform(doc: &Document, id: LayerId) -> bool {
    locked_moving(doc, id, doc.selection.is_some())
}

/// [`locked_for_transform`], where `selected` says whether a selection limits the layer itself.
fn locked_moving(doc: &Document, id: LayerId, selected: bool) -> bool {
    let Some(l) = doc.layer(id) else { return false };
    // An explicit stack rather than recursion: documents can nest deeply.
    let mut stack = vec![(l, group_locks(doc, id), doc.is_background(id))];
    while let Some((l, group, background)) = stack.pop() {
        let locks = transform_locks(l, group, background);
        // What is inside a group moves whole: only the layer itself is limited by the selection.
        if locks_refuse(locks, l, selected && l.id == id) {
            return true;
        }
        if let LayerContent::Group(g) = &l.content {
            stack.extend(g.children.iter().map(|c| (c, locks, false)));
        }
    }
    false
}

/// The layers Free Transform moves with the Layers panel's selection, bottom-to-top: with several
/// layers selected, every one that no selected group already carries, as in Photoshop (#6501). The
/// Background stays among them, so such a box refuses as locked (#11101, [`background_among`]).
/// With one layer selected, that layer; the active layer when nothing else is.
pub fn selection_targets(st: &crate::DocState) -> Vec<LayerId> {
    targets_of(&st.doc, st.selected_layers(), st.active_layer)
}

/// [`selection_targets`] for the layers `selected`, `active` the active one: what an `edit.transform`
/// without `layer` or `layers` moves, so a recorded step can drop a `layers` list that matches it.
pub(crate) fn targets_of(doc: &Document, selected: &[LayerId], active: Option<LayerId>) -> Vec<LayerId> {
    if selected.len() < 2 {
        return active.into_iter().collect();
    }
    let ids = crate::layer_multi_cmds::top_level(doc, selected);
    if ids.is_empty() { active.into_iter().collect() } else { ids }
}

/// The Background when it is among several layers one box would move: Photoshop refuses that Free
/// Transform with its locked-layer alert rather than leaving the Background out (#11101).
pub fn background_among(doc: &Document, ids: &[LayerId]) -> Option<LayerId> {
    if ids.len() < 2 {
        return None;
    }
    ids.iter().copied().find(|id| doc.is_background(*id))
}

/// What Transform Again moves with `targets` selected when the Background is among them or linked to
/// one of them: all of them and their linked layers, the Background too, which becomes a normal layer.
/// Measured: Again isn't refused there as the box is, and moves whole layers whatever is selected
/// (#28318). `None` without the Background, or with it as the only target.
pub(crate) fn again_with_background(doc: &Document, targets: &[LayerId]) -> Option<Vec<LayerId>> {
    let ids = crate::layer_multi_cmds::move_targets(doc, targets);
    let background = background_among(doc, &ids)?;
    (targets != [background]).then_some(ids)
}

/// The bounds of the layers `ids` together, as [`transform_bounds_of`] gives them without a selection.
pub(crate) fn whole_bounds_of(doc: &Document, ids: &[LayerId]) -> Rect {
    let mut doc = doc.clone();
    doc.selection = None;
    ids.iter().filter_map(|id| opaque_area(&doc, *id)).fold(transform_bounds_of(&doc, ids), |a, b| a.union(&b))
}

/// What the Background `id` shows when its surface has no alpha: the whole canvas and what lies past it. Its
/// content bounds leave out black there, the surface's default pixel. `None` for any other layer, and for a
/// Background with transparency to tell the two apart.
fn opaque_area(doc: &Document, id: LayerId) -> Option<Rect> {
    let surf = doc.layer(id).filter(|_| doc.is_background(id))?.surface()?;
    (!surf.default_is_clear()).then(|| doc.bounds().union(&surf.content_bounds()))
}

/// Whether any of `ids`, or any layer inside a group among them (nested groups included), is a
/// smart object with smart filters. A box over a group moves the layers in it, and a group selected
/// with its children keeps only the group as a root, so the children count too. Free Transform's
/// box says before it opens that the filters are applied again on commit (#17909). `edit.transform`
/// has no box: it applies the filters to the result at once.
pub fn smart_filtered_among(doc: &Document, ids: &[LayerId]) -> bool {
    fn filtered(l: &Layer) -> bool {
        match &l.content {
            LayerContent::Smart(sm) => !sm.smart_filters.is_empty(),
            LayerContent::Group(g) => g.children.iter().any(filtered),
            _ => false,
        }
    }
    ids.iter().filter_map(|id| doc.layer(*id)).any(filtered)
}

/// The layers one box over `targets` moves: `targets` with the layers linked to them, as the Move
/// tool takes them along. In Photoshop transforming one linked layer transforms the whole link
/// group (#11217). A linked Background joins only when it is a target itself: a link doesn't
/// bring it into a box over other layers. Commands that refuse such a link ask [`linked_background`] first.
pub fn box_targets(doc: &Document, targets: &[LayerId]) -> Vec<LayerId> {
    let mut ids = crate::layer_multi_cmds::move_targets(doc, targets);
    ids.retain(|id| targets.contains(id) || !doc.is_background(*id));
    ids
}

/// The Background when only a link brings it along with `targets`, none of which is locked in place itself: a locked
/// target is refused with its own text.
pub fn linked_background(doc: &Document, targets: &[LayerId]) -> Option<LayerId> {
    linked_only(doc, targets).into_iter().find(|id| doc.is_background(*id))
}

/// Whether a layer that only a link brings along with `targets` is locked in place, the Background included, while no
/// target is itself. The reference then says that linked layers are locked.
pub fn linked_layer_locked(doc: &Document, targets: &[LayerId]) -> bool {
    linked_only(doc, targets).into_iter().any(|id| doc.is_background(id) || locked_for_transform(doc, id))
}

/// The layers only a link brings along with `targets`; none when a target is the Background or locked in place itself.
fn linked_only(doc: &Document, targets: &[LayerId]) -> Vec<LayerId> {
    if targets.iter().any(|id| doc.is_background(*id) || locked_for_transform(doc, *id)) {
        return Vec::new();
    }
    let mut ids = crate::layer_multi_cmds::move_targets(doc, targets);
    ids.retain(|id| !targets.contains(id));
    ids
}

/// The `layers` param: the layers one box transforms together (at most 10000, each in the
/// document), without those a listed group carries. `None` when it isn't given.
pub(crate) fn layers_param(doc: &Document, p: &Value) -> Result<Option<Vec<LayerId>>> {
    let a = match p.get("layers") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Array(a)) if !a.is_empty() && a.len() <= 10_000 => a,
        Some(v) => return Err(bad(format!("`layers` is a non-empty list of at most 10000 layer ids, got {v}"))),
    };
    let mut ids = Vec::with_capacity(a.len());
    for v in a {
        let id = v.as_u64().map(LayerId).ok_or_else(|| bad(format!("`layers` holds layer ids, got {v}")))?;
        if doc.layer(id).is_none() {
            return Err(EngineError::NoLayer(id));
        }
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    Ok(Some(crate::layer_multi_cmds::top_level(doc, &ids)))
}

/// A horizontal paragraph contributes its text box, in document coordinates, to Free Transform.
fn paragraph_frame(layer: &Layer) -> Option<Rect> {
    if layer.frame.is_some() {
        return None;
    }
    let LayerContent::Text(text) = &layer.content else { return None };
    let TextShape::Box { x, y, width, height } = text.shape else { return None };
    if text.orientation != Orientation::Horizontal || width <= 0.0 || height <= 0.0 || text.transform.inverse().is_none() {
        return None;
    }
    let [x0, y0, width, height] = [x, y, width, height].map(f64::from);
    let (x1, y1) = (x0 + width, y0 + height);
    let corners = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|(x, y)| text.transform.apply(Point::new(x, y)));
    if corners.iter().any(|p| !p.x.is_finite() || !p.y.is_finite()) {
        return None;
    }
    let [a, b, c, d] = corners;
    Some(Rect::new(
        a.x.min(b.x).min(c.x).min(d.x).floor() as i32,
        a.y.min(b.y).min(c.y).min(d.y).floor() as i32,
        a.x.max(b.x).max(c.x).max(d.x).ceil() as i32,
        a.y.max(b.y).max(c.y).max(d.y).ceil() as i32,
    ))
}

/// The box Free Transform opens on the layers `ids` together: their frames ([`transform_frame`])
/// joined, as Show Transform Controls draws it; a lone point type layer's text box (#20036).
/// Empty when none of them has anything to move.
pub fn transform_frame_of(doc: &Document, ids: &[LayerId]) -> Rect {
    if let Some(b) = lone_point_type_frame(doc, ids) {
        return b;
    }
    ids.iter()
        .filter_map(|id| doc.layer(*id))
        .map(|l| paragraph_frame(l).unwrap_or_else(|| content_frame(doc, l)))
        .filter(|b| !b.is_empty())
        .fold(Rect::EMPTY, |a, b| a.union(&b))
}

/// [`transform_frame_of`] for several layers (#25373): their whole bounds joined, which a selection
/// does not clip, as the reference application's Free Transform opens its box over them. A linked
/// mask still cuts each layer to what it shows, so without a selection the two frames agree.
pub fn whole_frame_of(doc: &Document, ids: &[LayerId]) -> Rect {
    ids.iter()
        .filter_map(|id| doc.layer(*id))
        .map(|l| paragraph_frame(l).unwrap_or_else(|| shown_through_mask(l, whole_layer_bounds(doc, l))))
        .filter(|b| !b.is_empty())
        .fold(Rect::EMPTY, |a, b| a.union(&b))
}

/// The source bounds of a transform command on the layers `ids` together; a lone point type
/// layer's text box (#20036).
pub fn transform_bounds_of(doc: &Document, ids: &[LayerId]) -> Rect {
    if let Some(b) = lone_point_type_frame(doc, ids) {
        return b;
    }
    ids.iter()
        .filter_map(|id| doc.layer(*id))
        .map(|l| paragraph_frame(l).unwrap_or_else(|| transform_bounds(doc, l)))
        .filter(|b| !b.is_empty())
        .fold(Rect::EMPTY, |a, b| a.union(&b))
}

/// The memory (bytes) one Free Transform result or retained colour-source collection may take: Preferences › Performance ›
/// Memory Usage, which [`Session::apply_prefs`] sets, rather than a fixed 2³⁰ px, so a stitched
/// layer of a few gigapixels transforms on a machine that has the memory for it (#7807). Only the
/// size of the result counts, not where it lands, so moving a layer far off the canvas stays
/// allowed as far as the warp reaches ([`WARP_REACH`]). A scale past it is refused rather than
/// clipped (#3773): the warp would otherwise fill every tile of a result up to 2²¹ px on a side
/// before anything could fail.
static BUDGET: AtomicU64 = AtomicU64::new((crate::prefs::DEFAULT_MEMORY_USAGE_MB as u64) << 20);

/// Set the memory (bytes) one transform's result may take (see [`budget`]).
pub fn set_budget(bytes: u64) {
    BUDGET.store(bytes, Ordering::Relaxed);
}

/// The memory (bytes) one transform's result may take: Memory Usage.
pub fn budget() -> u64 {
    BUDGET.load(Ordering::Relaxed)
}

/// What [`check_budget`] holds a result to: [`budget`].
#[cfg(not(test))]
fn active_budget() -> u64 {
    budget()
}

/// Tests use a far lower budget, so proving a refusal never comes near allocating the real one:
/// 2²⁰ px of the widest format (32-bit CMYK with alpha, 20 MB), so a result within the old 2²⁰ px
/// test limit still fits at any depth.
#[cfg(test)]
fn active_budget() -> u64 {
    (1 << 20) * PixelFormat::new(ColorMode::Cmyk, SampleType::F32, true).bytes_per_pixel() as u64
}

/// Refuse a warp of the content inside `src` (pixels of `format`) by `h` whose result would take
/// more memory than the budget, or reach past where the warp places pixels (it would be clipped),
/// before anything is built. `what` names the surface in the message, which names the setting or
/// the reach rather than a shortage: nothing has been allocated yet.
pub(crate) fn check_budget(src: Rect, h: &Homography, what: &str, format: PixelFormat) -> Result<()> {
    check_budget_with_limit(src, h, what, format, active_budget())
}

/// [`check_budget`] against `budget` bytes (the tests price the production budget with it).
fn check_budget_with_limit(src: Rect, h: &Homography, what: &str, format: PixelFormat, budget: u64) -> Result<()> {
    let Some((w, ht)) = warp_output_size(src, h) else { return Ok(()) };
    check_output_budget_with_limit(w, ht, what, format, budget)?;
    if warp_output_clipped(src, h) {
        return Err(EngineError::Other(format!(
            "too large to transform: the transformed {what} would reach past ±{WARP_REACH} px, the farthest a transform places pixels; the document was not changed"
        )));
    }
    Ok(())
}

pub(crate) fn check_output_budget(w: u64, h: u64, what: &str, format: PixelFormat) -> Result<()> {
    check_output_budget_with_limit(w, h, what, format, active_budget())
}

/// Captured colour planes coexist, unlike their resampled results, which are written one
/// at a time. Price that source collection separately against the same Memory Usage limit.
pub(crate) fn check_source_budget(bytes: u64) -> Result<()> {
    let limit = active_budget();
    if bytes > limit {
        return Err(EngineError::Other(format!(
            "too large to transform: captured channel sources would need {} MB, more than the {} MB Memory Usage allows (Preferences › Performance); the document was not changed",
            bytes.div_ceil(1 << 20),
            limit >> 20,
        )));
    }
    Ok(())
}

fn check_output_budget_with_limit(w: u64, ht: u64, what: &str, format: PixelFormat, budget: u64) -> Result<()> {
    // The warp writes each tile into the result as it goes, so the result is what it holds; it
    // adds alpha to a format without it.
    let bpp = PixelFormat::new(format.mode, format.sample, true).bytes_per_pixel() as u64;
    let bytes = w.saturating_mul(ht).saturating_mul(bpp);
    if bytes > budget {
        let mb = |b: u64| b.div_ceil(1 << 20);
        return Err(EngineError::Other(format!(
            "too large to transform: the transformed {what} would be {w} x {ht} px ({} MB), more than the {} MB Memory Usage allows (Preferences › Performance); the document was not changed",
            mb(bytes),
            budget >> 20
        )));
    }
    Ok(())
}

/// [`check_budget`] for every warp [`transform_layer`] would make of `l` (for a group, of every
/// layer inside it), so a transform that doesn't fit is refused before any layer is built and a
/// group that partly fits isn't half-transformed.
fn check_layer_budget(lift: Option<Lift<'_>>, l: &Layer, h: &Homography, redraw: Option<(Affine, f32, PixelFormat)>) -> Result<()> {
    if h.is_identity() {
        return Ok(());
    }
    // An explicit stack rather than recursion: documents can nest deeply.
    let mut stack = vec![(l, lift)];
    while let Some((l, lift)) = stack.pop() {
        match &l.content {
            LayerContent::Group(g) => stack.extend(g.children.iter().map(|c| (c, None))),
            LayerContent::Text(t) => {
                if let Some(c) = &t.cache
                    && !crate::type_extra_cmds::missing_fonts_in_layer(t).is_empty()
                {
                    check_budget(c.content_bounds(), h, &format!("layer \"{}\"", l.name), c.format())?;
                    // Locally drawn fallback text gets fresh glyphs. Its actual ink and the
                    // renderer's working allocations can exceed the cached-pixel estimate.
                    if t.cache_from_file == Some(false)
                        && let Some((affine, dpi, format)) = redraw
                        && let Err(ink) =
                            photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner()).check_render_limits(t, dpi, format, &affine.mul(&t.transform))
                    {
                        return Err(text_redraw_error(&l.name, ink));
                    }
                }
            }
            LayerContent::Shape(_) => {}
            LayerContent::Smart(sm) => {
                if let Some(c) = &sm.cache {
                    check_budget(c.content_bounds(), h, "smart object", c.format())?;
                }
                if let Some(m) = &sm.filter_mask {
                    check_budget(m.surface.content_bounds(), h, "smart filter mask", m.surface.format())?;
                }
            }
            _ => {
                if let Some(surf) = l.surface() {
                    // With a selection only the lifted pixels are warped (`Lift::split`), unless
                    // the layer moves whole (a generative layer).
                    let src = match lift.filter(|_| !moves_whole(l)) {
                        Some(lift) => lift.area(surf),
                        None => surf.content_bounds(),
                    };
                    check_budget(src, h, &format!("layer \"{}\"", l.name), surf.format())?;
                }
                // A generative layer's other variations are warped with it.
                for v in l.generative.iter().flat_map(|g| &g.variations) {
                    check_budget(v.content_bounds(), h, &format!("layer \"{}\"", l.name), v.format())?;
                }
            }
        }
        if let Some(m) = &l.mask
            && m.linked
        {
            // With a selection only its region of the mask moves (`warp_gray_selected_with`).
            let src = match lift.filter(|_| !moves_whole(l)) {
                Some(lift) => lift.sel.content_bounds(),
                None => m.surface.content_bounds(),
            };
            check_budget(src, h, "layer mask", m.surface.format())?;
        }
    }
    Ok(())
}

/// `group` holds the locks `l` inherits from the groups around it ([`group_locks`]). A Background
/// is turned into a normal layer by the caller first ([`crate::extra_cmds::background_to_layer`]).
/// Refused, with `l` untouched, when a result would take more than [`budget`].
pub(crate) fn transform_layer(doc_sel: Option<&Surface>, group: Locks, l: &mut Layer, h: &Homography, affine: Option<Affine>, interp: Interp) -> Result<()> {
    transform_layer_with(doc_sel, group, l, h, affine, interp, &Interrupt::NONE)
}

/// [`transform_layer`] of a smart object's unpacked contents, whose canvas is `canvas`: a pixel
/// layer that reaches the canvas edge keeps it when shrunk, as the smart object's render does.
pub(crate) fn transform_layer_in_canvas(l: &mut Layer, h: &Homography, affine: Option<Affine>, interp: Interp, canvas: Rect) -> Result<()> {
    check_layer_budget(None, l, h, None)?;
    apply_transform(None, Locks::default(), l, h, affine, LayerInterpolation { canvas: Some(canvas), ..LayerInterpolation::uniform(interp) }, &Interrupt::NONE)
}

/// [`transform_layer`] with progress and cancellation for the pixel warp (the slow part on a
/// large layer, #1015).
fn transform_layer_with(
    doc_sel: Option<&Surface>,
    group: Locks,
    l: &mut Layer,
    h: &Homography,
    affine: Option<Affine>,
    interp: Interp,
    ctl: &Interrupt,
) -> Result<()> {
    let lift = doc_sel.map(Lift::of);
    check_layer_budget(lift, l, h, None)?;
    apply_transform(lift, group, l, h, affine, LayerInterpolation::uniform(interp), ctl)
}

/// Whether Free Transform samples these pixels bilinearly for every smooth method: 32-bit RGB
/// (#17880) and Grayscale.
fn smooth_is_bilinear(mode: ColorMode, sample: SampleType) -> bool {
    matches!(mode, ColorMode::Rgb | ColorMode::Grayscale) && sample == SampleType::F32
}

/// The sampler Free Transform uses for raster pixels and masks at the document's depth.
pub fn free_transform_raster_interpolation(doc: &Document, requested: Interp) -> Interp {
    if smooth_is_bilinear(doc.mode, doc.depth) && requested != Interp::Nearest { Interp::Bilinear } else { requested }
}

/// Free Transform uses bilinear for smooth sampling of 32-bit RGB and Grayscale pixels and masks.
/// Other layer content and callers such as canvas rotation keep their chosen interpolation.
#[derive(Clone, Copy)]
struct LayerInterpolation<'a> {
    pixels: Interp,
    other: Interp,
    /// General › Image Interpolation, which a smart object is drawn anew with; `None` keeps what it was drawn with.
    smart_placement: Option<Interp>,
    /// The canvas whose edge a pixel layer's downscale, and its linked mask's, repeats instead of
    /// fading (Convert to Layers).
    canvas: Option<Rect>,
    /// Where the masks of the smart objects drawn on whole pixels go ([`smart_masks`]).
    masks: &'a [SmartMasks],
    /// What a Background without alpha shows whole ([`opaque_area`]).
    opaque: Option<Rect>,
    /// The document's pixel format, which says what a smart object's own masks are warped with ([`Self::smart_method`]);
    /// `None` where the caller has no document, and the object's cache says.
    format: Option<PixelFormat>,
}

/// The map a smart object's own masks (linked layer mask, filter mask and linked vector mask) follow, in place of the
/// transform: a bicubic variant draws a scaled object into a box rounded to whole pixels (`snapped_placement`), and the
/// masks cut to the object's edge move from the box it was drawn in onto the box it is drawn in now (#28339).
struct SmartMasks {
    id: LayerId,
    map: Homography,
    /// The object as it was, without its cache: what its masks follow `h` from when it can't be drawn anew.
    before: Layer,
}

/// The [`SmartMasks`] of the smart objects in the trees of `ids` that a transform by `h` draws from or onto a
/// whole-pixel box ([`drawn_box_map`]). The masks of the others follow `h`.
fn smart_masks(doc: &Document, ids: &[LayerId], h: &Homography, interp: &LayerInterpolation) -> Vec<SmartMasks> {
    let mut masks = Vec::new();
    if h.is_identity() {
        return masks;
    }
    let mut pending: Vec<&Layer> = ids.iter().filter_map(|id| doc.layer(*id)).collect();
    while let Some(l) = pending.pop() {
        pending.extend(l.children().into_iter().flatten());
        let LayerContent::Smart(sm) = &l.content else { continue };
        let method = sm.interpolation.or(interp.smart_placement).unwrap_or_else(|| sm.sampling());
        if let Some(map) = drawn_box_map(doc, l, h, method) {
            let mut before = l.clone();
            if let LayerContent::Smart(sm) = &mut before.content {
                sm.cache = None;
            }
            masks.push(SmartMasks { id: l.id, map, before });
        }
    }
    masks
}

/// Where the masks of smart object `l` go when its placement moves by `h` and it is drawn anew with `method`: from the
/// pixels it was drawn in to those it is drawn in now, each its whole-pixel box or its exact placement. The method it was
/// last drawn with decides the first. `None` when neither is a whole-pixel box (the masks follow `h`), for a warped
/// object or one in a frame, and for one whose source can't be read.
fn drawn_box_map(doc: &Document, l: &Layer, h: &Homography, method: Interp) -> Option<Homography> {
    let LayerContent::Smart(sm) = &l.content else { return None };
    if l.frame.is_some() {
        return None;
    }
    let mut moved = sm.clone();
    moved.cache = None;
    let new = normalized(h.mul(&crate::smart_cmds::placement(sm)));
    crate::smart_cmds::set_placement(&mut moved, new);
    box_map(doc, sm, &moved, &Affine::IDENTITY, method)
}

/// Where the masks of smart object `old` go when it is drawn anew as `new` (its placement and source after the change) with
/// `method`: [`drawn_box_map`] between two states of the object, for a change of source as well as of placement. Both
/// boxes are what the render draws (`drawn_frame`), in source units: a vector source is rasterised at the scale of its
/// placement, which `snapped_placement` sees, not the placement's own.
///
/// `fit` is the map from the units of `new`'s source onto those of `old`'s that the change composed into the placement
/// (the fit of saved contents of another size, [`Affine::IDENTITY`] when the source keeps its units). The map steps
/// back over it, so it moves the masks from one box to the other in the document, not by the ratio of the two sources.
pub(crate) fn box_map(doc: &Document, old: &SmartObject, new: &SmartObject, fit: &Affine, method: Interp) -> Option<Homography> {
    use photocraft_algo::warp::{placement_interp, snapped_placement};
    let method = placement_interp(method, doc.pixel_format());
    let drawn = placement_interp(old.sampling(), doc.pixel_format());
    let identity = |w: &SmartObject| w.warp.as_ref().is_none_or(|w| w.is_identity());
    if (method == method.without_variants() && drawn == drawn.without_variants()) || !identity(old) || !identity(new) {
        return None;
    }
    // The placement in source units, snapped to whole pixels where the method does that.
    let placed = |sm: &SmartObject, method: Interp| -> Option<(Homography, bool)> {
        let (src, h, k) = crate::smart_cmds::drawn_frame(doc, sm)?;
        let units = Homography([k, 0.0, 0.0, 0.0, k, 0.0, 0.0, 0.0, 1.0]);
        Some(match snapped_placement(src, &h, method) {
            Some(snapped) => (normalized(snapped.mul(&units)), true),
            None => (normalized(h.mul(&units)), false),
        })
    };
    let ((from, from_snapped), (to, to_snapped)) = (placed(old, drawn)?, placed(new, method)?);
    if !from_snapped && !to_snapped {
        return None;
    }
    let into_new = crate::smart_cmds::affine_homography(&fit.inverse()?);
    let map = normalized(to.mul(&into_new).mul(&from.inverse()?));
    map.0.iter().all(|v| v.is_finite()).then_some(map)
}

/// `h` with a last element of 1 and, when it is affine but for rounding noise, an exactly affine last row.
fn normalized(h: Homography) -> Homography {
    let w = h.0[8];
    let mut m = if w.abs() > 1e-12 { h.0.map(|v| v / w) } else { h.0 };
    if m[6].abs() < 1e-12 && m[7].abs() < 1e-12 {
        (m[6], m[7]) = (0.0, 0.0);
    }
    Homography(m)
}

/// A vector mask's path mapped by the map of its smart object's masks.
fn map_mask_path(path: &photocraft_doc::vector::Path, map: &Homography) -> Result<photocraft_doc::vector::Path> {
    let m = map.0;
    Ok(if m[6] == 0.0 && m[7] == 0.0 {
        path.transform(&Affine { m: [m[0], m[3], m[1], m[4], m[2], m[5]] })
    } else {
        crate::vector_cmds::map_path(path, Some(map), None)?
    })
}

/// Moves the masks of smart object `l`, about to be drawn anew where it is but with `method`, onto the pixels that draw
/// fills (#28339). Call it while `l` still says how it was drawn.
pub(crate) fn follow_redraw(doc: &Document, l: &mut Layer, method: Interp) -> Result<()> {
    let stays = Homography([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
    let map = drawn_box_map(doc, l, &stays, method);
    follow_box_map(doc.pixel_format(), l, map, method)
}

/// Moves the masks of smart object `l` by `map` ([`box_map`]), as the pixels drawn with `method` moved.
pub(crate) fn follow_box_map(fmt: PixelFormat, l: &mut Layer, map: Option<Homography>, method: Interp) -> Result<()> {
    let Some(map) = map.filter(|m| !m.is_identity()) else { return Ok(()) };
    let method = photocraft_algo::warp::placement_interp(method, fmt);
    if let Some(m) = l.mask.as_mut()
        && m.linked
    {
        m.surface = warp_gray(&m.surface, &map, method)?;
    }
    if let LayerContent::Smart(sm) = &mut l.content
        && let Some(m) = &mut sm.filter_mask
    {
        m.surface = warp_gray(&m.surface, &map, method)?;
    }
    if let Some(vm) = l.vector_mask.as_mut()
        && vm.linked
    {
        vm.path = map_mask_path(&vm.path, &map)?;
    }
    Ok(())
}

impl LayerInterpolation<'_> {
    fn uniform(interp: Interp) -> Self {
        Self { pixels: interp, other: interp, smart_placement: None, canvas: None, masks: &[], opaque: None, format: None }
    }

    /// The whole-pixel map Convert to Layers draws a pixel layer's scale with when `method` is a bicubic variant (#28339).
    fn snapped(&self, h: &Homography, method: Interp) -> Option<Homography> {
        self.canvas.and_then(|canvas| photocraft_algo::warp::snapped_placement(canvas, h, method))
    }

    /// The `requested` method, or `default` when the request names none.
    fn free_transform(doc: &Document, requested: Option<Interp>, default: Interp) -> Self {
        let other = requested.unwrap_or(default);
        let pixels = free_transform_raster_interpolation(doc, other);
        // The preference decides for a smart object, whatever the request names (#28338).
        Self { pixels, other, smart_placement: Some(default), canvas: None, masks: &[], opaque: None, format: Some(doc.pixel_format()) }
    }

    /// The method smart object `sm`'s own masks are warped with: the one its pixels are drawn with, whatever the request
    /// names, as `placement_interp` folds it for the document's format (#28339).
    fn smart_method(&self, sm: &SmartObject) -> Interp {
        let sampling = sm.sampling();
        match self.format.or_else(|| sm.cache.as_ref().map(|c| c.format())) {
            Some(format) => photocraft_algo::warp::placement_interp(sampling, format),
            None => sampling,
        }
    }
}

/// How a transform of a whole layer samples its linked layer mask; `None` with no document open.
pub(crate) fn mask_sampling(s: &Session) -> Option<Interp> {
    let doc = &s.active()?.doc;
    if doc.mode == ColorMode::Indexed {
        return Some(Interp::Nearest);
    }
    let default = Interp::parse_all(s.prefs().general.image_interpolation.name());
    Some(LayerInterpolation::free_transform(doc, None, default).pixels)
}

/// Moves the linked masks of `l` by `a`, as a transform of the whole layer does, for a command that changes the layer's
/// content itself. Refused, with `l` untouched, when the mask would take more than [`budget`].
pub(crate) fn transform_linked_masks(l: &mut Layer, a: &Affine, interp: Interp) -> Result<()> {
    let h = crate::smart_cmds::affine_homography(a);
    if h.is_identity() {
        return Ok(());
    }
    if let Some(m) = l.mask.as_mut().filter(|m| m.linked) {
        check_budget(m.surface.content_bounds(), &h, "layer mask", m.surface.format())?;
        m.surface = warp_gray(&m.surface, &h, interp)?;
    }
    if let Some(vm) = l.vector_mask.as_mut().filter(|vm| vm.linked) {
        vm.path = vm.path.transform(a);
    }
    Ok(())
}

fn apply_transform(
    lift: Option<Lift<'_>>,
    group: Locks,
    l: &mut Layer,
    h: &Homography,
    affine: Option<Affine>,
    interp: LayerInterpolation,
    ctl: &Interrupt,
) -> Result<()> {
    crate::allocation::checkpoint("transforming pixels")?;
    let locks = transform_locks(l, group, lift.is_some_and(|lift| lift.fill.is_some()));
    refuse_locked(l, locks, lift.is_some())?;
    if h.is_identity() {
        if let LayerContent::Group(g) = &mut l.content {
            for c in g.children.iter_mut() {
                apply_transform(None, locks, c, h, affine, interp, ctl)?;
            }
        }
        return Ok(());
    }
    // With a selection only the selected pixels move, and so only the same region of a linked
    // mask (#205). Groups, type, shapes, smart objects and generative layers move whole.
    let lift = lift.filter(|_| !moves_whole(l));
    // The masks (and so a fill's frame) move, but a fill layer's cached render isn't warped:
    // drop it, the fill re-renders from its model (as `transform_layer_geometry` does).
    l.fill_cache = None;
    if let Some(f) = &mut l.frame {
        let a = affine.ok_or_else(|| bad("a frame supports affine transforms; select its image for perspective transforms"))?;
        f.transform = a.mul(&f.transform);
        if !f.valid() {
            return Err(bad("invalid frame transform"));
        }
    }
    // A smart object's masks follow the whole-pixel box it is drawn in, not the exact transform.
    let own = interp.masks.iter().find(|m| m.id == l.id).map(|m| m.map);
    // How a smart object's linked layer mask is warped, as its filter mask is (set in its arm below).
    let mut smart_mask = None;
    match &mut l.content {
        LayerContent::Group(g) => {
            for c in g.children.iter_mut() {
                apply_transform(None, locks, c, h, affine, interp, ctl)?;
            }
        }
        LayerContent::Text(t) => {
            let Some(a) = affine else {
                return Err(EngineError::Other("Distort and Perspective need rasterized type (Type › Rasterize Type Layer)".into()));
            };
            t.transform = a.mul(&t.transform);
            // Without its font, a type layer keeps its look: Photoshop transforms the pixels it has
            // (warning they may look fuzzy) instead of setting the text in a substitute (#7278).
            if crate::canvas_geom::keeps_own_pixels(t) {
                // Its saved record takes the change, not `t.transform`: import may have folded the
                // record's `Txt2` frame into `t.transform`, and reopening applies that frame again.
                // A record too short to hold a transform is rebuilt by `refresh_text`.
                t.psd_raw = t.psd_raw.as_deref().and_then(|r| photocraft_text::psd::transform_tysh(r, &a)).map(std::sync::Arc::new);
                if let Some(c) = &mut t.cache {
                    let src = c.content_bounds();
                    *c = warp_surface_with(c, src, h, interp.other, ctl)?.ok_or(EngineError::Cancelled)?;
                }
            }
        }
        LayerContent::Shape(sh) => match affine {
            Some(a) => crate::vector_cmds::transform_shape(sh, &a),
            // Distort and Perspective map the path and keep the shape (#3009).
            None => crate::vector_cmds::map_shape(sh, Some(h), None)?,
        },
        LayerContent::Smart(sm) => {
            // Smart objects keep the transform and re-render from their source afterwards
            // (`refresh_text`), so repeated transforms don't degrade the pixels. Distort and
            // Perspective keep the full projective map, so the fourth corner survives re-renders.
            match affine {
                Some(a) => crate::smart_cmds::transform_placement(sm, &a),
                None => crate::smart_cmds::set_placement(sm, h.mul(&crate::smart_cmds::placement(sm))),
            }
            if interp.smart_placement.is_some() {
                sm.drawn_interpolation = interp.smart_placement;
            }
            // Keep the placement sampler when the cached image has to stand in for the source.
            let sampling = sm.sampling();
            if let Some(c) = &mut sm.cache {
                let src = c.content_bounds();
                *c = warp_smart_cache(c, src, h, photocraft_algo::warp::placement_interp(sampling, c.format()))?;
            }
            // Its masks follow the method its pixels are drawn with, not the request's pick, which no bar shows for it.
            let masks_method = interp.smart_method(sm);
            smart_mask = Some(masks_method);
            if let Some(m) = &mut sm.filter_mask {
                m.surface = warp_gray_with(&m.surface, own.as_ref().unwrap_or(h), masks_method, ctl)?;
            }
        }
        _ => {
            // A generative layer moves whole, every variation warped as its pixels are, so the
            // variation picked afterwards shows the same transform (#17243).
            if let Some(g) = l.generative.as_mut() {
                for v in &mut std::sync::Arc::make_mut(g).variations {
                    *v = warp_whole(v, h, interp, ctl)?;
                }
            }
            if let Some(surf) = l.surface_mut() {
                let format = surf.format();
                let pixel_interp = if smooth_is_bilinear(format.mode, format.sample) { interp.pixels } else { interp.other };
                // `lift`: the selection, unless the layer moves whole (a generative layer).
                *surf = match lift {
                    // Only the selected pixels move: lift them, clear them, warp and paste back. The
                    // lifted pixels' own bounds are the edge a stretch repeats (#3773).
                    Some(lift) => {
                        let (lifted, mut rest) = lift.split(surf)?;
                        let moved = warp_surface_with(&lifted, lifted.content_bounds(), h, pixel_interp, ctl)?.ok_or(EngineError::Cancelled)?;
                        composite_over(&mut rest, &moved);
                        rest.prune();
                        rest
                    }
                    None => warp_whole(surf, h, interp, ctl)?,
                };
            }
        }
    }
    if let Some(m) = l.mask.as_mut()
        && m.linked
    {
        m.surface = match lift {
            Some(lift) => warp_gray_selected_with(&m.surface, lift.sel, h, interp.pixels, m.surface.default_pixel().first().copied().unwrap_or(0.0), ctl)?,
            // The mask of a pixel layer, a group or a smart object stays on the pixels, also where those land on whole pixels.
            None => {
                let snapped = match &l.content {
                    LayerContent::Raster(_) | LayerContent::Group(_) => interp.snapped(h, interp.pixels),
                    LayerContent::Smart(_) => own,
                    _ => None,
                };
                warp_gray_in(&m.surface, snapped.as_ref().unwrap_or(h), smart_mask.unwrap_or(interp.pixels), interp.canvas, ctl)?
            }
        };
    }
    if let Some(vm) = l.vector_mask.as_mut()
        && vm.linked
    {
        // As the linked mask above: a pixel layer's or a group's path follows the whole pixels they are drawn on.
        let on_pixels = match &l.content {
            LayerContent::Raster(_) | LayerContent::Group(_) if lift.is_none() => {
                interp.snapped(h, interp.pixels).map(|s| Affine { m: [s.0[0], 0.0, 0.0, s.0[4], s.0[2], s.0[5]] })
            }
            _ => None,
        };
        vm.path = match (own, on_pixels.or(affine)) {
            (Some(map), _) => map_mask_path(&vm.path, &map)?,
            (None, Some(a)) => vm.path.transform(&a),
            (None, None) => crate::vector_cmds::map_path(&vm.path, Some(h), None)?,
        };
    }
    Ok(())
}

/// Refuses to transform `l` when `locks` ([`transform_locks`]) keep it in place: [`locks_refuse`], where
/// `selected` says whether a selection limits the layer.
fn refuse_locked(l: &Layer, locks: Locks, selected: bool) -> Result<()> {
    if locks_refuse(locks, l, selected) {
        return Err(EngineError::Other(format!("layer \"{}\" is locked", l.name)));
    }
    Ok(())
}

/// A pixel surface warped whole by `h`, sampled as [`apply_transform`] samples a pixel layer.
fn warp_whole(surf: &Surface, h: &Homography, interp: LayerInterpolation, ctl: &Interrupt) -> Result<Surface> {
    let format = surf.format();
    let pixel_interp = if smooth_is_bilinear(format.mode, format.sample) { interp.pixels } else { interp.other };
    let filled;
    let (surf, src) = match interp.opaque.filter(|_| !surf.default_is_clear()) {
        Some(area) => {
            filled = filled_over(surf, area)?;
            (&filled, area)
        }
        None => (surf, surf.content_bounds()),
    };
    // Convert to Layers scales with a bicubic variant as the smart object's placement does. Content past the canvas would be
    // lost there, so it takes the general path, onto the same whole pixels.
    if let Some(canvas) = interp.canvas.filter(|c| !src.is_empty() && c.contains_rect(&src))
        && let Some(scaled) = photocraft_algo::warp::scale_with_variant(surf, canvas, h, pixel_interp)?
    {
        return Ok(scaled);
    }
    if let Some(canvas) = interp.canvas
        && let Some(snapped) = interp.snapped(h, pixel_interp)
    {
        return Ok(photocraft_algo::warp::warp_in_box(surf, src, &snapped, pixel_interp, canvas)?);
    }
    match interp.canvas {
        Some(canvas) => warp_surface_in_canvas_with(surf, src, h, pixel_interp, canvas, ctl)?,
        None => warp_surface_with(surf, src, h, pixel_interp, ctl)?,
    }
    .ok_or(EngineError::Cancelled)
}

/// `surf` with alpha, opaque over `area` and clear outside it. A warp leaves out the tiles a surface doesn't
/// hold, so those of an opaque default pixel are put in; whole ones share one tile.
fn filled_over(surf: &Surface, area: Rect) -> Result<Surface> {
    let fmt = surf.format();
    let source = surf.try_convert(PixelFormat::new(fmt.mode, fmt.sample, true))?;
    let mut out = Surface::new(source.format());
    let solid = out.try_solid_tile(&source.default_pixel())?;
    for c in area.tiles() {
        let part = c.rect().intersect(&area);
        if part == c.rect() {
            out.put_tiles([(c, source.tile(c).unwrap_or(&solid).clone())]);
        } else {
            out.try_write_region(part, &crate::allocation::read_region(&source, part, "transforming pixels")?)?;
        }
    }
    Ok(out)
}

/// The selected pixels a transform or warp moves out of a pixel layer.
#[derive(Clone, Copy)]
pub(crate) struct Lift<'a> {
    pub(crate) sel: &'a Surface,
    /// What the area left behind takes on the Background ([`Vacated::of`]); elsewhere it is transparent.
    pub(crate) fill: Option<Vacated>,
}

impl<'a> Lift<'a> {
    pub(crate) fn of(sel: &'a Surface) -> Self {
        Self { sel, fill: None }
    }

    /// Where the pixels [`Lift::split`] takes out of `surf` can lie.
    fn area(&self, surf: &Surface) -> Rect {
        match self.fill {
            Some(fill) => fill.area(surf, self.sel),
            None => surf.content_bounds().intersect(&self.sel.content_bounds()),
        }
    }

    /// The layer split by this selection ([`split_selected`], [`Vacated::split`]).
    pub(crate) fn split(&self, surf: &Surface) -> Result<(Surface, Surface)> {
        match self.fill {
            Some(fill) => fill.split(surf, self.sel),
            None => split_selected(surf, self.sel),
        }
    }
}

/// The background colour that a transform or warp of a selected part of the Background leaves behind. The
/// Background can't hold transparency and stays the Background, as when the Move tool cuts it (#28099).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vacated {
    color: [f32; 4],
    canvas: Rect,
}

impl Vacated {
    /// `None` for any layer but the Background, and without a selection: the whole Background becomes a
    /// normal layer first (Free Transform keeps it when its move rounds to none).
    pub fn of(doc: &Document, id: LayerId, background: [f32; 4]) -> Option<Self> {
        let part = doc.selection.is_some() && doc.is_background(id) && doc.layer(id).is_some_and(|l| !moves_whole(l));
        let color = in_color_table(doc, [background[0], background[1], background[2], 1.0]);
        part.then_some(Self { color, canvas: doc.bounds() })
    }

    /// The selected part of the Background. Without an alpha channel, black pixels are the surface's default and
    /// not in its content bounds, but they show and move: the whole canvas counts.
    fn area(&self, surf: &Surface, sel: &Surface) -> Rect {
        sel.content_bounds().intersect(&self.canvas.union(&surf.content_bounds()))
    }

    /// [`split_selected`], the area the selected pixels leave filled with the colour.
    pub fn split(&self, surf: &Surface, sel: &Surface) -> Result<(Surface, Surface)> {
        let area = self.area(surf, sel);
        let (lifted, _) = split_area(surf, sel, area)?;
        // Over the layer's own pixels, not over what the lift left: at a soft edge the colour covers its share
        // of an opaque pixel, which stays opaque.
        let mut rest = surf.try_convert(lifted.format())?;
        crate::pixels::try_fill_surface(&mut rest, area, self.color, Some(sel), false)?;
        Ok((lifted, rest))
    }
}

/// The nearest colour an Indexed Color document's table has for the opaque `color`; the stored RGB of the transparent
/// entry is no colour of its own. `color` itself in the other modes.
fn in_color_table(doc: &Document, color: [f32; 4]) -> [f32; 4] {
    use photocraft_algo::quantize::{Dither, quantize};
    let Some(table) = doc.color_table.as_ref().filter(|_| doc.mode == ColorMode::Indexed) else { return color };
    let clear = table.transparent.map(usize::from);
    let colors: Vec<[u8; 3]> = table.colors.iter().enumerate().filter(|(i, _)| Some(*i) != clear).map(|(_, c)| *c).collect();
    let mut px = [color];
    if !colors.is_empty() {
        quantize(&mut px, 1, &colors, Dither::None, 0.0, None);
    }
    px[0]
}

/// The selection a transform or warp lifts pixels by. An Indexed Color document can't hold the blends of a soft
/// edge, so there a pixel moves whole when it is at least half selected, and else stays (measured).
pub(crate) fn lifting_selection(doc: &Document, sel: Option<Surface>) -> Result<Option<Surface>> {
    let sel = match sel {
        Some(sel) if doc.mode == ColorMode::Indexed => sel,
        other => return Ok(other),
    };
    // Outside its tiles a selection holds its default coverage, which may be selected (an inverted selection).
    let area = sel.content_bounds();
    let outside = if sel.default_pixel().first().is_some_and(|&v| v >= 0.5) { 1.0 } else { 0.0 };
    let mut hard = Surface::with_default(sel.format(), &vec![outside; sel.format().channels()]);
    if !area.is_empty() {
        let mut px = crate::allocation::read_region(&sel, area, "transforming selected pixels")?;
        px.iter_mut().for_each(|v| *v = if *v >= 0.5 { 1.0 } else { 0.0 });
        hard.try_write_region(area, &px)?;
        hard.prune();
    }
    Ok(Some(hard))
}

/// Split a layer surface by a selection: (selected pixels, everything else), both with alpha.
pub fn split_selected(surf: &Surface, sel: &Surface) -> Result<(Surface, Surface)> {
    split_area(surf, sel, surf.content_bounds())
}

/// [`split_selected`] for the pixels of a layer on `canvas`. Where the surface's default pixel is opaque (it has no
/// alpha channel, or had none before an edit gave it one), black or CMYK paper white can equal it and is then not in
/// the content bounds: there the whole canvas counts (#29674).
pub fn split_layer_pixels(surf: &Surface, sel: &Surface, canvas: Rect) -> Result<(Surface, Surface)> {
    let content = surf.content_bounds();
    let opaque = !surf.format().alpha || surf.default_pixel().last().is_some_and(|a| *a > 0.0);
    if !opaque {
        return split_area(surf, sel, content);
    }
    let pixels = content.union(&canvas);
    // Beyond its content a selection holds its default coverage: only where that is none do its bounds limit the lift.
    let bounded = sel.default_pixel().first().is_none_or(|k| *k <= 0.0);
    split_area(surf, sel, if bounded { pixels.intersect(&sel.content_bounds()) } else { pixels })
}

/// [`split_selected`] for the pixels of `src`; the others stay as they are.
fn split_area(surf: &Surface, sel: &Surface, src: Rect) -> Result<(Surface, Surface)> {
    let fmt = surf.format();
    let with_alpha = PixelFormat::new(fmt.mode, fmt.sample, true);
    let mut lifted = Surface::new(with_alpha);
    let mut rest = surf.try_convert(with_alpha)?;
    if src.is_empty() {
        return Ok((lifted, rest));
    }
    let n = with_alpha.channels();
    let px = crate::allocation::read_region(&rest, src, "transforming selected pixels")?;
    let mut lp = crate::allocation::filled(px.len(), 0.0, "transforming selected pixels")?;
    lp.copy_from_slice(&px);
    let mut rp = px;
    let w = src.width() as usize;
    // A pixel the selection fully lifts out is reset to the surface's (transparent) default;
    // keeping its colour would make `content_bounds` still count it, so the layer's bounds would
    // include the area the pixels were moved from.
    let mut rest_clear = rest.default_pixel();
    if rest_clear.last().is_some_and(|a| *a > 0.0) {
        rest_clear.fill(0.0);
    }
    for (i, (l, r)) in lp.chunks_exact_mut(n).zip(rp.chunks_exact_mut(n)).enumerate() {
        let (x, y) = (src.x0 + (i % w) as i32, src.y0 + (i / w) as i32);
        let k = sel.sample_channel(x, y, 0);
        // The selection lifts its share of a pixel's coverage, up to all of it, as Move does
        // (`float_cmds::cut_piece`, #7655): a layer's own transparency loaded as the selection
        // lifts it whole and leaves no ghost behind (#5595), and so does the selection a move
        // leaves, the moved pixels' alpha, with no a × (1 − a) of a soft edge behind (#10461).
        // An opaque pixel splits as k and 1 − k.
        let a = l[n - 1];
        let lifted = a.min(k.max(0.0));
        l[n - 1] = lifted;
        r[n - 1] = (a - lifted).max(0.0);
        // Likewise an unselected pixel leaves nothing in the lifted surface, so its bounds are the
        // selected pixels' (what a stretch repeats at the edge, #3773).
        if l[n - 1] <= 0.0 {
            l.fill(0.0);
        }
        if r[n - 1] <= 0.0 {
            r.iter_mut().zip(&rest_clear).for_each(|(d, c)| *d = *c);
        }
    }
    lifted.try_write_region(src, &lp)?;
    lifted.prune();
    rest.try_write_region(src, &rp)?;
    Ok((lifted, rest))
}

/// Moves layer `id` by `affine` (document → document) as `edit.transform` does: its content, linked
/// masks and Smart Filter mask follow, and type, shapes and smart objects re-render. The document
/// selection is left alone, and a plain move keeps its fraction ([`landing_move`] is the command's).
pub(crate) fn transform_by(doc: &mut Document, id: LayerId, affine: Affine, interp: Interp) -> Result<()> {
    transform_by_map(doc, id, &crate::smart_cmds::affine_homography(&affine), Some(affine), interp)
}

/// Moves layer `id` of the scratch document `doc` by `h` (and `affine` when it is affine), for a live preview:
/// sampled bilinearly, or by the nearest pixel with `nearest`. Fails as the command does. To show what
/// `edit.transform` commits, pass the map of [`landing_move`] where it gives one.
pub fn preview_transform(doc: &mut Document, id: LayerId, h: &Homography, affine: Option<Affine>, nearest: bool) -> Result<()> {
    transform_by_map(doc, id, h, affine, if nearest { Interp::Nearest } else { Interp::Bilinear })
}

/// Whether `edit.transform` refuses to move layer `id` by `h` (and `affine` when it is affine) for its size: a
/// result past the memory budget or the warp's reach. For a live preview made at a reduced size, which would pass.
pub fn transform_too_large(doc: &Document, id: LayerId, h: &Homography, affine: Option<Affine>) -> bool {
    let moved = landing_move(doc, id, h);
    let (h, affine) = moved.as_ref().map_or((h, affine), |(h, a)| (h, Some(*a)));
    let redraw = affine.map(|a| (a, doc.resolution_dpi, doc.pixel_format()));
    doc.layer(id).is_some_and(|l| check_layer_budget(None, l, h, redraw).is_err())
}

/// [`transform_by`] with the map already built, and `affine` only when it is affine (Distort and
/// Perspective results aren't: their smart object keeps the full projective placement).
pub(crate) fn transform_by_map(doc: &mut Document, id: LayerId, h: &Homography, affine: Option<Affine>, interp: Interp) -> Result<()> {
    let masks = smart_masks(doc, &[id], h, &LayerInterpolation::uniform(interp));
    transform_and_redraw(doc, id, h, affine, interp, &masks)
}

/// [`transform_by_map`] by the affine part of a smart object's Reset Transform, which also clears its Warp: `h` is the
/// map its placement takes. How the masks follow is read while the Warp still says how the object was drawn.
pub(crate) fn reset_by_map(doc: &mut Document, id: LayerId, h: &Homography) -> Result<()> {
    let interp = Interp::Bicubic;
    let masks = smart_masks(doc, &[id], h, &LayerInterpolation::uniform(interp));
    if let Some(LayerContent::Smart(sm)) = doc.layer_mut(id).map(|l| &mut l.content) {
        sm.warp = None;
    }
    transform_and_redraw(doc, id, h, None, interp, &masks)
}

fn transform_and_redraw(doc: &mut Document, id: LayerId, h: &Homography, affine: Option<Affine>, interp: Interp, masks: &[SmartMasks]) -> Result<()> {
    let group = group_locks(doc, id);
    let format = doc.pixel_format();
    let redraw = affine.map(|a| (a, doc.resolution_dpi, doc.pixel_format()));
    let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
    // Price the smart object caches before they are taken: the fallback warp below isn't budgeted.
    check_layer_budget(None, l, h, redraw)?;
    let taken = crate::smart_cmds::take_caches(std::slice::from_mut(l));
    let sampling = LayerInterpolation { masks, format: Some(format), ..LayerInterpolation::uniform(interp) };
    apply_transform(None, group, l, h, affine, sampling, &Interrupt::NONE)?;
    redraw_transformed(doc, &[id], h, affine, taken, sampling, &Interrupt::NONE)
}

/// Draws the layers `ids`, just transformed by `h` with `interp`, anew. A smart object that can't be drawn keeps its
/// cache, moved by `h`, and its masks follow those pixels, not the box a redraw would have filled ([`SmartMasks`]).
fn redraw_transformed(
    doc: &mut Document,
    ids: &[LayerId],
    h: &Homography,
    affine: Option<Affine>,
    taken: Vec<(LayerId, Surface)>,
    interp: LayerInterpolation,
    ctl: &Interrupt,
) -> Result<()> {
    let snapshot = doc.clone();
    for &id in ids {
        if let Some(l) = doc.layer_mut(id) {
            refresh_transformed_content(&snapshot, l, !h.is_identity())?;
        }
    }
    // The caches were taken before the transform: an object still without one was not drawn.
    let undrawn: Vec<&SmartMasks> =
        interp.masks.iter().filter(|m| matches!(doc.layer(m.id).map(|l| &l.content), Some(LayerContent::Smart(sm)) if sm.cache.is_none())).collect();
    crate::smart_cmds::restore_unrendered(doc, taken, |c, sampling| warp_smart_cache(c, c.content_bounds(), h, sampling))?;
    for own in undrawn {
        let mut plain = own.before.clone();
        apply_transform(None, Locks::default(), &mut plain, h, affine, LayerInterpolation { masks: &[], ..interp }, ctl)?;
        let Some(l) = doc.layer_mut(own.id) else { continue };
        l.mask = plain.mask;
        l.vector_mask = plain.vector_mask;
        if let (LayerContent::Smart(sm), LayerContent::Smart(plain), LayerContent::Smart(before)) = (&mut l.content, plain.content, &own.before.content) {
            sm.filter_mask = plain.filter_mask;
            // Not drawn anew: what says which box it was drawn in stays.
            sm.drawn_interpolation = before.drawn_interpolation;
        }
    }
    Ok(())
}

fn text_redraw_error(name: &str, ink: Rect) -> EngineError {
    EngineError::Other(format!(
        "too large to transform: the transformed layer \"{name}\" would be {} x {} px, beyond the text rendering limit; the document was not changed",
        ink.width(),
        ink.height()
    ))
}

pub(crate) fn refresh_text(doc: &Document, l: &mut Layer) {
    let _ = refresh_transformed_content(doc, l, false);
}

pub(crate) fn refresh_transformed_content(doc: &Document, l: &mut Layer, check_fallback: bool) -> Result<()> {
    match &mut l.content {
        // Its pixels were transformed with it: only the saved type record follows.
        LayerContent::Text(t) if crate::canvas_geom::keeps_own_pixels(t) => crate::type_cmds::refresh_record(doc, t),
        // The layout preflight cannot see all the work done by the colour glyph painter.
        // Propagate a failed redraw so the enclosing edit discards its working document.
        LayerContent::Text(t) if check_fallback && t.cache_from_file == Some(false) && !crate::type_extra_cmds::missing_fonts_in_layer(t).is_empty() => {
            crate::type_cmds::refresh_checked(doc, t).map_err(|ink| text_redraw_error(&l.name, ink))?;
        }
        LayerContent::Text(t) => crate::type_cmds::refresh(doc, t),
        LayerContent::Shape(sh) => crate::vector_cmds::refresh_shape(doc, sh),
        LayerContent::Smart(_) => {
            // Unavailable sources keep the warped cache.
            let _ = crate::smart_cmds::refresh_layer(doc, l);
        }
        LayerContent::Group(g) => {
            for child in &mut g.children {
                refresh_transformed_content(doc, child, check_fallback)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// Normal-blend `top` over `dst` (both straight alpha, same format).
/// Works tile by tile in parallel on `top`'s allocated tiles: fully opaque tiles share their
/// `Arc<Tile>` directly with `dst`, and opaque/transparent pixels on border tiles copy encoded
/// bytes without a whole-region `f32` round trip.
pub(crate) fn composite_over(dst: &mut Surface, top: &Surface) {
    use photocraft_geom::TileCoord;
    use photocraft_raster::Tile;
    use rayon::prelude::*;
    use std::sync::Arc;

    let fmt = dst.format();
    let n = fmt.channels();
    if n == 0 || !fmt.alpha || top.format() != fmt {
        return;
    }
    let a = n - 1;
    if top.default_pixel().get(a).is_none_or(|&ta| ta <= 0.0) {
        let top_tiles: Vec<(TileCoord, Arc<Tile>)> = top.tiles().map(|(&tc, t)| (tc, t.clone())).collect();
        if top_tiles.is_empty() {
            return;
        }
        let dst_ref = &*dst;
        let edits: Vec<(TileCoord, Arc<Tile>)> =
            top_tiles.into_par_iter().filter_map(|(tc, tile)| composite_tile(dst_ref, tc, tile, false).ok().flatten()).collect();
        dst.put_tiles(edits);
        return;
    }
    let b = top.content_bounds();
    if b.is_empty() {
        return;
    }
    let t = top.read_region(b);
    let mut d = dst.read_region(b);
    for (dp, tp) in d.chunks_exact_mut(n).zip(t.chunks_exact(n)) {
        let (ta, da) = (tp[a], dp[a]);
        let oa = ta + da * (1.0 - ta);
        if oa > 0.0 {
            for c in 0..a {
                dp[c] = (tp[c] * ta + dp[c] * da * (1.0 - ta)) / oa;
            }
        }
        dp[a] = oa;
    }
    dst.write_region(b, &d);
}

/// Composite one native-format tile. Checked callers propagate scratch and allocation failures.
fn composite_tile(
    dst_ref: &Surface,
    tc: photocraft_geom::TileCoord,
    top_tile: std::sync::Arc<photocraft_raster::Tile>,
    checked: bool,
) -> Result<Option<(photocraft_geom::TileCoord, std::sync::Arc<photocraft_raster::Tile>)>> {
    use photocraft_color::{SampleType, read_sample};
    use std::sync::Arc;
    let fmt = dst_ref.format();
    let n = fmt.channels();
    let a = n - 1;
    let bpp = fmt.bytes_per_pixel();
    let alpha_off = bpp - fmt.sample.bytes();
    let dst_empty_default = dst_ref.default_bytes().iter().all(|&b| b == 0);
    let tb = if checked { top_tile.try_bytes().map_err(photocraft_raster::AllocationError::ScratchRead)? } else { top_tile.bytes() };
    let all_opaque = match fmt.sample {
        SampleType::U8 => tb.chunks_exact(bpp).all(|px| px.get(alpha_off) == Some(&u8::MAX)),
        SampleType::U16 => tb.chunks_exact(bpp).all(|px| px.get(alpha_off..bpp) == Some(&[u8::MAX, u8::MAX])),
        SampleType::F32 => tb.chunks_exact(bpp).all(|px| read_sample(px, SampleType::F32, a) == 1.0),
    };
    if all_opaque {
        drop(tb);
        return Ok(Some((tc, top_tile)));
    }
    let all_transparent = match fmt.sample {
        SampleType::U8 => tb.chunks_exact(bpp).all(|px| px.get(alpha_off) == Some(&0)),
        SampleType::U16 => tb.chunks_exact(bpp).all(|px| px.get(alpha_off..bpp) == Some(&[0, 0])),
        SampleType::F32 => tb.chunks_exact(bpp).all(|px| read_sample(px, SampleType::F32, a) <= 0.0),
    };
    if all_transparent {
        return Ok(None);
    }
    if dst_ref.tile(tc).is_none() && dst_empty_default {
        let clean_zero = match fmt.sample {
            SampleType::U8 => tb.chunks_exact(bpp).all(|px| px.get(alpha_off) != Some(&0) || px.iter().all(|&b| b == 0)),
            SampleType::U16 => tb.chunks_exact(bpp).all(|px| px.get(alpha_off..bpp) != Some(&[0, 0]) || px.iter().all(|&b| b == 0)),
            SampleType::F32 => tb.chunks_exact(bpp).all(|px| read_sample(px, SampleType::F32, a) > 0.0 || px.iter().all(|&b| b == 0)),
        };
        if clean_zero {
            drop(tb);
            return Ok(Some((tc, top_tile)));
        }
    }
    let mut out_tile = match dst_ref.tile(tc) {
        Some(dt) => {
            if checked {
                dt.try_clone()?
            } else {
                (**dt).clone()
            }
        }
        None => dst_ref.try_default_tile()?,
    };
    let mut tp = [0.0f32; 8];
    let mut dp = [0.0f32; 8];
    for (out_px, top_px) in out_tile.bytes_mut().chunks_exact_mut(bpp).zip(tb.chunks_exact(bpp)) {
        match fmt.sample {
            SampleType::U8 => {
                let ta_b = top_px[alpha_off];
                if ta_b == 0 {
                    continue;
                }
                if ta_b == u8::MAX {
                    out_px.copy_from_slice(top_px);
                    continue;
                }
            }
            SampleType::U16 => {
                if top_px[alpha_off..bpp] == [0, 0] {
                    continue;
                }
                if top_px[alpha_off..bpp] == [u8::MAX, u8::MAX] {
                    out_px.copy_from_slice(top_px);
                    continue;
                }
            }
            SampleType::F32 => {
                let ta = read_sample(top_px, SampleType::F32, a);
                if ta <= 0.0 {
                    continue;
                }
                if ta == 1.0 {
                    out_px.copy_from_slice(top_px);
                    continue;
                }
            }
        }
        for c in 0..n {
            tp[c] = read_sample(top_px, fmt.sample, c);
            dp[c] = read_sample(out_px, fmt.sample, c);
        }
        let (ta, da) = (tp[a], dp[a]);
        let oa = ta + da * (1.0 - ta);
        if oa > 0.0 {
            for c in 0..a {
                dp[c] = (tp[c] * ta + dp[c] * da * (1.0 - ta)) / oa;
            }
        }
        dp[a] = oa;
        photocraft_raster::encode_pixel(&fmt, &dp[..n], out_px);
    }
    Ok(Some((tc, Arc::new(out_tile))))
}

/// Checked sparse composite for edits that must reject a failed tile before installation.
pub(crate) fn composite_over_checked(dst: &mut Surface, top: &Surface, ctl: &photocraft_raster::Interrupt) -> Result<()> {
    use rayon::prelude::*;
    let cancelled = || if ctl.cancelled() { Err(EngineError::Cancelled) } else { Ok(()) };
    cancelled()?;
    let fmt = dst.format();
    if !fmt.alpha || fmt.channels() == 0 || top.format() != fmt || top.default_pixel().last().is_some_and(|&a| a != 0.0) {
        return Err(EngineError::Other("incompatible warp surfaces".into()));
    }
    let dst_ref = &*dst;
    let mut tiles = crate::allocation::capacity(top.tile_count(), "compositing warped tiles")?;
    tiles.extend(top.tiles().map(|(&tc, tile)| (tc, tile.clone())));
    let edits: Result<Vec<_>> = tiles
        .into_par_iter()
        .map(|(tc, tile)| {
            cancelled()?;
            composite_tile(dst_ref, tc, tile, true)
        })
        .collect();
    cancelled()?;
    dst.put_tiles(edits?.into_iter().flatten());
    Ok(())
}

/// The relative form (`scaleX`, `scaleY` in percent, `rotate` in degrees clockwise, `dx`, `dy`
/// in pixels), as Photoshop records a Free Transform: scale and rotate about the frame's
/// named reference point (the centre by default), then move. `None` when none of them is given.
fn relative_matrix(p: &Value, rect: [f64; 4]) -> Result<Option<Homography>> {
    let num = |k: &str| -> Result<Option<f64>> {
        match p.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => v.as_f64().filter(|f| f.is_finite()).map(Some).ok_or_else(|| bad(format!("`{k}` must be a finite number"))),
        }
    };
    let (sx, sy, rot, dx, dy) = (num("scaleX")?, num("scaleY")?, num("rotate")?, num("dx")?, num("dy")?);
    if sx.is_none() && sy.is_none() && rot.is_none() && dx.is_none() && dy.is_none() {
        return Ok(None);
    }
    let (sx, sy) = (sx.unwrap_or(100.0) / 100.0, sy.unwrap_or(100.0) / 100.0);
    if sx.abs() < 1e-6 || sy.abs() < 1e-6 {
        return Err(bad("`scaleX` and `scaleY` must not be 0"));
    }
    let [cx, cy] = crate::select_extra_cmds::reference_point("edit.transform", p, rect)?;
    let (sin, cos) = rot.unwrap_or(0.0).to_radians().sin_cos();
    // (x, y) → translate(-c) → scale → rotate → translate(c + d).
    let (a, b, c, d) = (sx * cos, sx * sin, -sy * sin, sy * cos);
    let e = cx + dx.unwrap_or(0.0) - a * cx - c * cy;
    let f = cy + dy.unwrap_or(0.0) - b * cx - d * cy;
    Ok(Some(Homography([a, c, e, b, d, f, 0.0, 0.0, 1.0])))
}

/// Whether the relative form `p` only scales: Transform Again repeats that about the same point
/// (#28319). What it does after a rotation or a move given as numbers is not measured.
fn only_scales(p: &Value) -> bool {
    let set = |k: &str, neutral: f64| p.get(k).and_then(Value::as_f64).is_some_and(|v| v != neutral);
    (set("scaleX", 100.0) || set("scaleY", 100.0)) && !["rotate", "dx", "dy"].into_iter().any(|k| set(k, 0.0))
}

fn quad_param(p: &Value) -> Option<[[f64; 2]; 4]> {
    let a = p.get("quad")?.as_array()?;
    if a.len() != 4 {
        return None;
    }
    let mut q = [[0.0; 2]; 4];
    for (i, v) in a.iter().enumerate() {
        let c = v.as_array()?;
        q[i] = [c.first()?.as_f64()?, c.get(1)?.as_f64()?];
    }
    Some(q)
}

/// Transform the resolved layer or isolated scalar channel through one geometric map.
fn transform(s: &mut Session, p: &Value) -> Result<Value> {
    // The shape tools' bounding box, Transform Again and Edit › Transform's presets run this command and name the
    // step as the reference does. Passed in, not renamed after: the edit may land later as a job.
    let step_name = match p.get("stepName") {
        None | Some(Value::Null) => "Free Transform",
        Some(v) => STEP_NAMES
            .into_iter()
            .find(|name| v.as_str() == Some(name))
            .ok_or_else(|| bad("`stepName` must be \"Transform Path\", \"Transform Again\", \"Flip Horizontal\", \"Flip Vertical\" or \"Rotate\""))?,
    };
    let with_background = match p.get("withBackground") {
        None | Some(Value::Null) => false,
        Some(v) => v.as_bool().ok_or_else(|| bad("`withBackground` must be true or false"))?,
    };
    let p = &crate::channel_transform::params(s, p)?;
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let many = layers_param(&st.doc, p)?;
    if many.is_some()
        && (!matches!(p.get("layer"), None | Some(Value::Null))
            || !matches!(crate::channel_cmds::target_of(p), crate::channel_cmds::Target::Pixels)
            || crate::channel_transform::is_color(p))
    {
        return Err(bad("`layers` moves layers: pass it without `layer` or a mask or channel `target`"));
    }
    let explicit = crate::commands::explicit_layer(s, p)?;
    let id = explicit.or(st.active_layer);
    crate::channel_transform::check_locks(&st.doc, id, p)?;
    let lone_bounds = if many.is_some() || p["target"] == "pixels" {
        None
    } else if crate::channel_transform::is_color(p) {
        crate::channel_transform::source_bounds(&st.doc, id, p)?
    } else {
        // Borrowing a scalar surface is cheap; price only its selected working region in
        // the worker. Untouched, distant sparse samples must not impose the colour cap.
        lone_target(&st.doc, id, p)?.map(|surf| crate::channel_transform::bounds(&st.doc, id, surf, p)).transpose()?
    };
    let id = match (id, lone_bounds.is_some() && crate::channel_cmds::is_channel_target(p)) {
        (_, true) => None,
        (Some(id), false) => Some(id),
        (None, false) if many.is_some() => None,
        (None, false) => return Err(EngineError::Other("no active layer".into())),
    };
    let listed = many.is_some();
    // Set when Transform Again takes the Background along: whole layers move and the selection goes.
    let mut whole = false;
    // The layers the box moves: those listed, the one named, or else the layer selection (#6501).
    let mut ids: Vec<LayerId> = match (many, explicit) {
        (Some(ids), _) => ids,
        _ if lone_bounds.is_some() => Vec::new(),
        (None, Some(id)) => vec![id],
        (None, None) => {
            let ids = selection_targets(st);
            if let Some(all) = with_background.then(|| again_with_background(&st.doc, &ids)).flatten() {
                whole = true;
                all
            } else if let Some(bg) = background_among(&st.doc, &ids) {
                let name = st.doc.layer(bg).map_or("Background", |l| l.name.as_str());
                return Err(EngineError::Other(format!("layer \"{name}\" is locked")));
            } else {
                ids
            }
        }
    };
    if let Some(missing) = ids.iter().find(|id| st.doc.layer(**id).is_none()) {
        return Err(EngineError::NoLayer(*missing));
    }
    // The named layer or the selection takes its linked layers along, as the Move tool does: in
    // Photoshop transforming one linked layer transforms the whole link group (#11217), but not a
    // linked Background it didn't target ([`box_targets`]). A caller listing `layers` gets
    // exactly those.
    if !listed {
        ids = box_targets(&st.doc, &ids);
    }
    let rect = match p.get("rect").and_then(Value::as_array) {
        Some(r) if r.len() == 4 => {
            let v: Vec<f64> = r.iter().map(|x| x.as_f64().unwrap_or(0.0)).collect();
            [v[0], v[1], v[2], v[3]]
        }
        _ => {
            let b = match lone_bounds {
                Some(bounds) => bounds,
                None if whole => whole_bounds_of(&st.doc, &ids),
                None => transform_bounds_of(&st.doc, &ids),
            };
            if b.is_empty() {
                return Err(EngineError::Other("nothing to transform".into()));
            }
            [b.x0 as f64, b.y0 as f64, b.x1 as f64, b.y1 as f64]
        }
    };
    let mut percent_scale = false;
    let h = if let Some(q) = quad_param(p) {
        Homography::rect_to_quad(rect, q).ok_or_else(|| bad("degenerate quad"))?
    } else if let Some(m) = p.get("matrix").and_then(Value::as_array) {
        let v: Vec<f64> = m.iter().filter_map(Value::as_f64).collect();
        if v.len() != 6 {
            return Err(bad("matrix must be [a, b, c, d, e, f]"));
        }
        // Affine [a b c d e f] maps (x, y) → (a·x + c·y + e, b·x + d·y + f).
        Homography([v[0], v[2], v[4], v[1], v[3], v[5], 0.0, 0.0, 1.0])
    } else if let Some(m) = relative_matrix(p, rect)? {
        percent_scale = only_scales(p);
        m
    } else {
        return Err(bad("pass `quad` (where the rect's corners go), `matrix`, or `scaleX`/`scaleY`/`rotate`/`dx`/`dy`"));
    };
    if h.inverse().is_none() {
        return Err(bad("the transform collapses the layer"));
    }
    let affine = affine_of(&h);
    let moved = box_move(&st.doc, &ids, &h, affine, s.transform_proxy_factor);
    let percent_scale = affine.filter(|_| percent_scale).map(|affine| affine.m);
    let interp = p.get("interpolation").and_then(Value::as_str).map(Interp::parse_all);
    let default = Interp::parse_all(s.prefs().general.image_interpolation.name());
    let params = p.clone();
    let background = s.tools.background;
    let layers: Vec<u64> = ids.iter().map(|id| id.0).collect();
    // A background job when started with `Session::start` (#1015): the warp of a large layer runs
    // on a worker with progress, and can be cancelled.
    crate::jobs::edit_job_then(
        s,
        step_name,
        move |doc, _, ctx| {
            if whole {
                doc.selection = None;
            }
            ctx.stage(0.0, 1.0, "Transforming", |ctl| {
                check_cancelled(ctl)?;
                let planes = crate::channel_transform::planes_with_interrupt(doc, id, &params, background, ctl)?;
                let rounds_to_none = moved.as_ref().is_some_and(|(h, _)| h.is_identity());
                let (h, affine) = moved.as_ref().map_or((&h, affine), |(h, a)| (h, Some(*a)));
                if let Some(planes) = &planes {
                    validate_planes(doc, planes, h)?;
                }
                transform_doc(doc, id, &ids, planes.as_deref(), h, affine, rounds_to_none, (interp, default), background, ctl)
            })
        },
        move |s, ()| {
            crate::edit_cmds::remember_percent_scale(s, percent_scale);
            Ok(json!({"rect": rect, "layers": layers}))
        },
    )
}

/// Validate the captured native planes in the worker, before any write is published.
fn validate_planes(doc: &Document, planes: &[crate::channel_transform::Plane], h: &Homography) -> Result<()> {
    for plane in planes {
        let source = doc.selection.as_ref().map_or_else(|| plane.surface.content_bounds(), |s| crate::channel_transform::selection_bounds(s, doc.bounds()));
        check_channel_geometry(source, plane.surface.format(), h, plane.original_area())?;
    }
    Ok(())
}

/// The native scalar output limits shared by commits and interactive preview preflight.
/// This performs only bounded geometry arithmetic; it allocates no source or output pixels.
pub fn check_channel_geometry(source: Rect, format: PixelFormat, h: &Homography, original: Option<Rect>) -> Result<()> {
    crate::channel_transform::validate_area(source)?;
    let source_corners = [
        [f64::from(source.x0), f64::from(source.y0)],
        [f64::from(source.x1), f64::from(source.y0)],
        [f64::from(source.x1), f64::from(source.y1)],
        [f64::from(source.x0), f64::from(source.y1)],
    ];
    let denominators = source_corners.map(|[x, y]| h.0[6] * x + h.0[7] * y + h.0[8]);
    if denominators.iter().any(|v| !v.is_finite() || v.abs() < 1e-12) || denominators.iter().any(|v| v.signum() != denominators[0].signum()) {
        return Err(bad("channel transform crosses a perspective horizon"));
    }
    let points = source_corners.map(|[x, y]| h.apply(x, y));
    let b = points
        .iter()
        .fold([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY], |b, &(x, y)| [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)]);
    if b.iter().any(|v| !v.is_finite() || v.abs() > f64::from(1 << 28)) {
        return Err(bad("channel transform coordinates are out of range"));
    }
    // Report the user's transform-memory budget before the additional tile-padding cap.
    check_budget(source, h, "mask or channel", format)?;
    crate::channel_transform::validate_area(Rect::new(b[0].floor() as i32, b[1].floor() as i32, b[2].ceil() as i32, b[3].ceil() as i32))?;
    if let Some(original) = original {
        let m = h.0;
        let integer_translation = m[0] == m[8]
            && m[4] == m[8]
            && m[1] == 0.0
            && m[3] == 0.0
            && m[6] == 0.0
            && m[7] == 0.0
            && (m[2] / m[8]).fract() == 0.0
            && (m[5] / m[8]).fract() == 0.0;
        let output = if integer_translation {
            Rect::new(b[0].floor() as i32, b[1].floor() as i32, b[2].ceil() as i32, b[3].ceil() as i32)
        } else {
            photocraft_algo::transform::warp_output_bounds(source, h).unwrap_or(Rect::EMPTY)
        };
        crate::channel_transform::validate_area(original.union(&output))?;
    }
    Ok(())
}

/// The affine form of `h`; `None` for a perspective map.
fn affine_of(h: &Homography) -> Option<Affine> {
    let m = h.0;
    (m[6].abs() < 1e-12 && m[7].abs() < 1e-12).then(|| Affine { m: [m[0] / m[8], m[3] / m[8], m[1] / m[8], m[4] / m[8], m[2] / m[8], m[5] / m[8]] })
}

/// `h` with its offset on whole pixels when it only moves (no scale, turn or skew), with its affine form;
/// `None` for any other map. The reference application puts a moved pixel layer on whole pixels, so its
/// pixels keep their values, while a scale or turn keeps the fraction (#28955). Halves round up, also
/// below zero, as the edges of a scale do.
fn whole_pixel_move(h: &Homography, affine: Option<Affine>, factor: u32) -> Option<(Homography, Affine)> {
    let [a, b, c, d, e, f] = affine?.m;
    // A box given as a quad has float noise in its scale, and its offset may lie a hair below a half.
    const NOISE: f64 = 1e-9;
    let only_moves = [a - 1.0, b, c, d - 1.0].iter().all(|v| v.abs() < NOISE);
    if !only_moves || h.is_identity() {
        return None;
    }
    let k = f64::from(factor.max(1));
    let whole = |v: f64| (v * k + 0.5 + NOISE).floor() / k;
    let moved = Affine { m: [1.0, 0.0, 0.0, 1.0, whole(e), whole(f)] };
    Some((crate::smart_cmds::affine_homography(&moved), moved))
}

/// The map Free Transform applies to isolated samples, on the full-resolution grid even in a proxy.
pub fn channel_landing(h: Homography, factor: u32) -> Homography {
    whole_pixel_move(&h, affine_of(&h), factor).map_or(h, |(moved, _)| moved)
}

/// Does Free Transform move `l`, with every layer inside it, as pixels? Type, shapes and smart objects redraw
/// from their source at any offset, and a frame keeps its own geometry.
fn moves_as_pixels(l: &Layer) -> bool {
    // An explicit stack rather than recursion: documents can nest deeply.
    let mut stack = vec![l];
    while let Some(l) = stack.pop() {
        if l.frame.is_some() || matches!(l.content, LayerContent::Text(_) | LayerContent::Shape(_) | LayerContent::Smart(_)) {
            return false;
        }
        stack.extend(l.children().into_iter().flatten());
    }
    true
}

/// [`whole_pixel_move`] of a box over the layers `ids` (none for a lone mask or channel). One offset for all the
/// box moves, so nothing drifts apart: with any layer that keeps the fraction, all do.
fn box_move(doc: &Document, ids: &[LayerId], h: &Homography, affine: Option<Affine>, factor: u32) -> Option<(Homography, Affine)> {
    let as_pixels = ids.iter().filter_map(|id| doc.layer(*id)).all(moves_as_pixels);
    if as_pixels { whole_pixel_move(h, affine, factor) } else { None }
}

/// The map `edit.transform` moves layer `id`, and the layers linked to it, by when asked for `h`, with its affine
/// form, when that isn't `h` itself: a plain move of pixels lands on whole pixels. Ask it of the full-size
/// document: a preview's copy may be reduced, or hold type and smart objects as pixels.
pub fn landing_move(doc: &Document, id: LayerId, h: &Homography) -> Option<(Homography, Affine)> {
    box_move(doc, &box_targets(doc, &[id]), h, affine_of(h), 1)
}

/// The edit of [`transform`]: the layers `ids` (or the lone mask or channel of `id`) and the
/// selection outline.
#[allow(clippy::too_many_arguments)]
fn transform_doc(
    doc: &mut Document,
    id: Option<LayerId>,
    ids: &[LayerId],
    planes: Option<&[crate::channel_transform::Plane]>,
    h: &Homography,
    affine: Option<Affine>,
    rounds_to_none: bool,
    (requested, default): (Option<Interp>, Interp),
    background: [f32; 4],
    ctl: &Interrupt,
) -> Result<()> {
    let sampling = LayerInterpolation::free_transform(doc, requested, default);
    let sel = doc.selection.as_ref();
    let carries = planes.is_some() || carries_selection(doc, ids);
    // The selection outline moves too: price it, with the map that moves it, before anything is built.
    if let Some(sel) = sel.filter(|_| carries && !h.is_identity()) {
        let bounds = if planes.is_some() { crate::channel_transform::selection_bounds(sel, doc.bounds()) } else { sel.content_bounds() };
        check_budget(bounds, h, "selection", sel.format())?;
    }
    if let Some(planes) = planes {
        if !h.is_identity() {
            let sel = sel.map(|s| crate::channel_transform::finite_selection(s, doc.bounds(), ctl)).transpose()?;
            for plane in planes {
                use crate::channel_cmds::Target;
                let interp = match plane.target() {
                    Target::Mask | Target::Alpha(_) | Target::QuickMask => sampling.pixels,
                    _ => sampling.other,
                };
                let surf = &plane.surface;
                if ctl.cancelled() {
                    return Err(EngineError::Cancelled);
                }
                let src = sel.as_ref().map_or_else(|| surf.content_bounds(), Surface::content_bounds);
                check_budget(src, h, "mask or channel", surf.format())?;
                let moved = match &sel {
                    Some(sel) => warp_gray_selected_with(surf, sel, h, interp, plane.cut_fill, ctl)?,
                    None => warp_gray_with(surf, h, interp, ctl)?,
                };
                plane.write(doc, id, moved, ctl)?;
            }
            // Move the outline once, after every plane used the original coverage.
            if let Some(sel) = &sel {
                doc.selection = Some(warp_gray_with(sel, h, Interp::Bilinear, ctl)?).filter(|s| !s.content_bounds().is_empty());
            }
        }
        return Ok(());
    }
    if ids.is_empty() {
        return Err(EngineError::Other("no active layer".into()));
    }
    let masks = smart_masks(doc, ids, h, &sampling);
    let sampling = LayerInterpolation { masks: &masks, ..sampling };
    let sel = sel.cloned();
    // Smooth sampling would blend colours the table of an Indexed Color document doesn't have. The reference
    // application samples its pixels without smoothing whatever method is chosen, as Image Size does (#27070).
    let sampling = if doc.mode == ColorMode::Indexed { LayerInterpolation { pixels: Interp::Nearest, other: Interp::Nearest, ..sampling } } else { sampling };
    let sel = if h.is_identity() { sel } else { lifting_selection(doc, sel)? };
    // A group moves whole: the selection doesn't limit what is inside it.
    let layer_sel = |l: &Layer| if l.is_group() { None } else { sel.as_ref() };
    // Every layer is priced before any is built, so one that doesn't fit leaves all as they were.
    let redraw = affine.map(|a| (a, doc.resolution_dpi, doc.pixel_format()));
    for &id in ids {
        let l = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
        let fill = Vacated::of(doc, id, background);
        check_layer_budget(layer_sel(l).map(|sel| Lift { sel, fill }), l, h, redraw)?;
        if fill.is_none()
            && !h.is_identity()
            && let (Some(area), Some(surf)) = (opaque_area(doc, id), l.surface())
        {
            check_budget(area, h, &format!("layer \"{}\"", l.name), surf.format())?;
        }
    }
    let mut taken = Vec::new();
    for &id in ids {
        let group = group_locks(doc, id);
        // A move that rounds to none leaves the Background as it is; Lock All still refuses it.
        if rounds_to_none && doc.is_background(id) {
            let l = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
            refuse_locked(l, transform_locks(l, group, true), doc.selection.is_some())?;
            continue;
        }
        // The whole Background becomes a normal layer before it transforms; a selected part of it moves
        // over the background colour and leaves it the Background.
        let fill = Vacated::of(doc, id, background);
        let opaque = if fill.is_none() { opaque_area(doc, id) } else { None };
        if fill.is_none() {
            crate::extra_cmds::background_to_layer(doc, id);
        }
        let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
        let doc_sel = layer_sel(l);
        if !h.is_identity() {
            taken.extend(crate::smart_cmds::take_caches(std::slice::from_mut(l)));
        }
        apply_transform(doc_sel.map(|sel| Lift { sel, fill }), group, l, h, affine, LayerInterpolation { opaque, ..sampling }, ctl)?;
    }
    if !h.is_identity() {
        // Type layers re-render from their new transform.
        redraw_transformed(doc, ids, h, affine, taken, sampling, ctl)?;
        // The selection outline moves with the pixels; layers that move whole leave it.
        if let Some(sel) = doc.selection.as_ref().filter(|_| carries) {
            doc.selection = Some(warp_gray_with(sel, h, Interp::Bilinear, ctl)?).filter(|s| !s.content_bounds().is_empty());
        }
    }
    Ok(())
}

pub fn specs() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: "edit.transform",
        label: "Free Transform",
        menu: &[],
        shortcut: None,
        params: r##"{"layer":id|name?,"layers":[id,…]? (several whole layers; mutually exclusive with layer or a channel target; default for pixels = selected layers; refused as locked when Background is among several),"withBackground":bool=false (when repeating a whole-layer transform without explicit layer ids, take a selected or linked Background along as a normal layer and drop the selection),"rect":[x0,y0,x1,y1]? (source frame; default = raster pixels: layer content intersected with selection; text: its text frame when available; group, shape or smart pixels: whole layer; mask or saved channel: selection bounds if present, otherwise target content; colour: native sample area intersected with selection. Relative reference points use this frame),"quad":[[x,y]×4]? (where the frame's corners go, clockwise from top-left),"matrix":[a,b,c,d,e,f]? (affine alternative),"scaleX":%?,"scaleY":%?,"rotate":deg?,"dx":px?,"dy":px?,"reference":"center|topLeft|top|topRight|left|right|bottomLeft|bottom|bottomRight"|[x,y]="center" (relative alternative: scale and rotate about this point, then move),"interpolation":"bicubic|bilinear|nearest|bicubicSharper|bicubicSmoother|bicubicAutomatic"=Preferences › General › Image Interpolation, "bicubicAutomatic" out of the box (pixels, masks and channels: Smoother and Sharper use Image Size's filters; Automatic is Sharper along an axis that shrinks and Smoother along one that grows when the box keeps its axes, and Bicubic otherwise; 32-bit RGB and Grayscale layer pixels, raster masks, saved channels and Quick Mask use Bilinear for smooth methods; does not apply to smart objects or to their linked masks and filter masks: they are always drawn with the preference (Smoother, Sharper and Automatic in 8 and 16-bit RGB only, elsewhere as Bicubic), unless layer.smartObjects.setInterpolation gave them a method of their own),"stepName":"Transform Path|Transform Again|Flip Horizontal|Flip Vertical|Rotate"? (History step name; the shape tools' bounding box sends Transform Path, Transform Again its own name, Edit › Transform's flips and rotations theirs; default "Free Transform"; any other value is refused),"target":"pixels"|"mask"|"filterMask"|"quickMask"|{"channel":i}|{"color":i}|{"colors":[i,…]}=Channels panel target (selected colour components share one geometry and selection outline; a colour component, alpha/spot channel, Quick Mask or unlinked mask transforms alone; a linked mask follows the layer unless a selection isolates it or it is the only movable mask of a lone adjustment layer; a filter mask moves its smart object; an explicit layer without target transforms the layer)}"##,
        enabled: has_layer,
        journal: true,
        run: transform,
    }]
}

mod painted_bounds;

#[cfg(test)]
#[path = "transform_cmds/transform_whole_pixel_move_tests.rs"]
mod transform_whole_pixel_move_tests;

#[cfg(test)]
#[path = "transform_background_selection_tests.rs"]
mod transform_background_selection_tests;

#[cfg(test)]
#[path = "transform_indexed_table_tests.rs"]
mod transform_indexed_table_tests;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod multi_tests;

#[cfg(test)]
mod reconciliation_tests;

#[cfg(test)]
#[path = "transform_cmds/transform_selection_lock_tests.rs"]
mod transform_selection_lock_tests;

#[cfg(test)]
#[path = "transform_cmds/transform_interpolation_tests.rs"]
mod transform_interpolation_tests;

#[cfg(test)]
#[path = "transform_cmds/transform_float_bilinear_tests.rs"]
mod transform_float_bilinear_tests;

#[cfg(test)]
#[path = "transform_cmds/transform_scale_edges_tests.rs"]
mod transform_scale_edges_tests;

#[cfg(test)]
#[path = "transform_point_type_frame_tests.rs"]
mod transform_point_type_frame_tests;

#[cfg(test)]
#[path = "transform_paragraph_type_frame_tests.rs"]
mod transform_paragraph_type_frame_tests;

#[cfg(test)]
#[path = "transform_masked_frame_tests.rs"]
mod transform_masked_frame_tests;
