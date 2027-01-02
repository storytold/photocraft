//! Art History Brush: stylized, oriented dabs sampled from a history state.

use photocraft_algo::art_history::{self, Dab, MAX_COVERAGE, MAX_DABS, NativeBlend, RNG_SEED, StampError, StampParams, Style, Tip, TipMask, TipShape};
use photocraft_color::BlendMode;
use photocraft_engine_core::hidden_target::art_history_bits16_first;
use photocraft_geom::{Point, Rect};
use photocraft_paint::retouch::{Region, alpha_index};
use photocraft_paint::{BrushContext, BrushSettings, MAX_BRUSH_SIZE};
use serde_json::{Value, json};

use super::{EngineError, PresetStoreExt, Result, Session, bad, blend_param, damage_json, parse_brush, run_stroke};

const CMD: &str = "paint.artHistoryBrush";
const MAX_POINTS: usize = 4096;

fn err(msg: impl Into<String>) -> EngineError {
    bad(CMD, msg)
}

fn object(p: &Value) -> Result<&serde_json::Map<String, Value>> {
    p.as_object().ok_or_else(|| err("expected an object"))
}

fn finite(v: Option<&Value>, _key: &str) -> Result<Option<f32>> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_f64().filter(|x| x.is_finite()).map(|x| x as f32).ok_or_else(|| err("invalid number")).map(Some),
    }
}

fn finite_key(p: &Value, key: &str, default: f32) -> Result<f32> {
    match finite(p.get(key), key)? {
        None => Ok(default),
        Some(v) => Ok(v),
    }
}

fn ranged(p: &Value, key: &str, default: f32, lo: f32, hi: f32) -> Result<f32> {
    let v = finite_key(p, key, default)?;
    if (lo..=hi).contains(&v) { Ok(v) } else { Err(err(format!("`{key}` must be a number {lo}..{hi}"))) }
}

fn points(p: &Value) -> Result<Vec<[f32; 3]>> {
    let Some(arr) = p.get("points").and_then(Value::as_array) else {
        return Err(err("no stroke points"));
    };
    if arr.is_empty() {
        return Err(err("no stroke points"));
    }
    if arr.len() > MAX_POINTS {
        return Err(err("too many points"));
    }
    let mut out = Vec::with_capacity(arr.len());
    for q in arr {
        let Some(a) = q.as_array() else {
            return Err(err("invalid number"));
        };
        let (Some(x), Some(y)) = (a.first(), a.get(1)) else {
            return Err(err("invalid number"));
        };
        let x = x.as_f64().filter(|v| v.is_finite()).ok_or_else(|| err("invalid number"))?;
        let y = y.as_f64().filter(|v| v.is_finite()).ok_or_else(|| err("invalid number"))?;
        let pressure = match a.get(2) {
            Some(value) => value.as_f64().filter(|v| v.is_finite()).ok_or_else(|| err("invalid number"))?,
            None => 1.0,
        };
        out.push([x as f32, y as f32, pressure.clamp(0.0, 1.0) as f32]);
    }
    if out.is_empty() {
        return Err(err("no stroke points"));
    }
    Ok(out)
}

/// The stroke's random series (#31194). The tool sends a new one with every press, so the recorded
/// params repeat their strokes; without it a command keeps one fixed series per `state` row.
fn stroke_seed(p: &Value) -> Result<u32> {
    match p.get("seed") {
        None | Some(Value::Null) => Ok(0),
        // A client may write every number as a float: 7.0 is a whole number too.
        Some(v) => v
            .as_f64()
            .filter(|n| n.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(n))
            .map(|n| n as u32)
            .ok_or_else(|| err("`seed` must be a whole number 0..4294967295")),
    }
}

fn style_of(p: &Value) -> Result<Style> {
    match p.get("style") {
        None | Some(Value::Null) => Ok(Style::TightShort),
        Some(v) => {
            let Some(s) = v.as_str() else {
                return Err(err("unknown Art History style"));
            };
            Style::parse(s).ok_or_else(|| err("unknown Art History style"))
        }
    }
}

/// Largest radius a picture tip is drawn at; a larger tip enlarges that drawing.
const MAX_PICTURE_RADIUS: f32 = 1024.0;

/// The shape `brush` gives the strokes' dabs (#31944): its picture tip, else its Roundness and
/// Angle. `sizes_vary` also draws a picture at the smaller sizes a lighter press needs. The other
/// Brush Settings sections were not measured with this tool and stay out.
fn tip_shape(brush: &BrushSettings, size: f32, sizes_vary: bool) -> TipShape {
    let computed = || TipShape::computed(brush.roundness, brush.angle);
    if !brush.tip.bitmap().is_some_and(|t| t.is_valid()) {
        return computed();
    }
    let ctx = BrushContext::new(&BrushSettings { tip: brush.tip.clone(), ..Default::default() });
    let mut masks = Vec::new();
    let mut radius = (size / 2.0).clamp(0.5, MAX_PICTURE_RADIUS);
    loop {
        let mut dab = photocraft_paint::Dab::round(Point::new(0.0, 0.0), radius, 1.0);
        (dab.angle, dab.roundness) = (brush.angle.to_radians(), brush.roundness.clamp(0.01, 1.0));
        (dab.flip_x, dab.flip_y) = (brush.flip_x, brush.flip_y);
        let drawn = ctx.footprint(&dab, 0);
        masks.push(TipMask { radius, centre: [-drawn.rect.x0 as f32, -drawn.rect.y0 as f32], width: drawn.rect.width() as usize, data: drawn.cov });
        if !sizes_vary || radius <= 1.0 {
            break;
        }
        radius /= 2.0;
    }
    TipShape::picture(masks).unwrap_or_else(computed)
}

fn union_bounds(dabs: &[Dab], shape: &TipShape) -> Result<Rect> {
    let mut r = Rect::EMPTY;
    for d in dabs {
        let (x0, y0, x1, y1) = shape.bounds(d).ok_or_else(|| err("stroke too large"))?;
        r = r.union(&Rect::new(x0, y0, x1, y1));
    }
    if r.is_empty() {
        return Err(err("no stroke points"));
    }
    Ok(r)
}

fn selection_mask(sel: Option<&photocraft_raster::Surface>, rect: Rect) -> Option<Vec<f32>> {
    let sel = sel?;
    let w = rect.width() as usize;
    let h = rect.height() as usize;
    let mut v = vec![0.0f32; w.saturating_mul(h)];
    for y in rect.y0..rect.y1 {
        for x in rect.x0..rect.x1 {
            let i = ((y - rect.y0) as usize).saturating_mul(w).saturating_add((x - rect.x0) as usize);
            if let Some(slot) = v.get_mut(i) {
                *slot = sel.sample_channel(x, y, 0);
            }
        }
    }
    Some(v)
}

/// White in a colour mode's own channels, which Tolerance measures from (#28459) and a generated
/// stroke's colour is taken over where the source is see-through (#31974); `None` for the modes
/// that were not measured.
fn mode_white(mode: photocraft_color::ColorMode) -> Option<&'static [f32]> {
    use photocraft_color::ColorMode;
    match mode {
        ColorMode::Rgb => Some(&[1.0; 3]),
        ColorMode::Grayscale => Some(&[1.0]),
        // No ink.
        ColorMode::Cmyk => Some(&[0.0; 4]),
        // L 100, a 0, b 0.
        ColorMode::Lab => Some(&[1.0, 128.0 / 255.0, 128.0 / 255.0]),
        ColorMode::Bitmap | ColorMode::Indexed | ColorMode::Multichannel | ColorMode::Duotone => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn stamp_region(
    dest: &mut Region,
    src: &Region,
    dabs: &[Dab],
    strokes: &[art_history::Stroke],
    shape: &TipShape,
    hardness: f32,
    opacity: f32,
    flow: f32,
    tolerance: f32,
    sel: Option<&[f32]>,
    lock: bool,
    alpha: Option<usize>,
    white: Option<&[f32]>,
    blend: Option<NativeBlend>,
) -> Result<u32> {
    if dest.ch != src.ch {
        return Err(err("source and destination do not match"));
    }
    let dest_w = dest.width();
    let dest_h = dest.height();
    let dest_origin = (dest.rect.x0, dest.rect.y0);
    let src_w = src.width();
    let src_h = src.height();
    let src_origin = (src.rect.x0, src.rect.y0);
    let ch = dest.ch;
    let mut p = StampParams {
        dest: &mut dest.data,
        dest_w,
        dest_h,
        dest_origin,
        src: &src.data,
        src_w,
        src_h,
        src_origin,
        ch,
        dabs,
        hardness,
        opacity,
        flow,
        tolerance,
        tile: 64,
        selection: sel,
        lock_transparent: lock,
        alpha,
        white,
    };
    match art_history::stamp_strokes(&mut p, strokes, shape, blend) {
        Ok(n) => Ok(n),
        Err(StampError::Empty) => Err(err("no stroke points")),
        Err(StampError::Mismatched) => Err(err("source and destination do not match")),
        Err(StampError::TooLarge) => Err(err("stroke too large")),
    }
}

/// The reference application's alerts for the refusals below (#12638); a hidden target is
/// [`photocraft_engine_core::hidden_target::ART_HISTORY_HIDDEN`].
pub const LOCKED: &str = "Could not use the art history brush because the layer is locked.";
pub const GROUP: &str = "Could not use the art history brush because the pixels in a group cannot be edited without merging the group.";
pub const LACKS_LAYER: &str = "Could not use the art history brush because the history state lacks a corresponding layer.";
pub const LACKS_CHANNEL: &str = "Could not use the art history brush because the history state lacks a corresponding channel.";
pub const CANVAS_SIZE: &str = "Could not use the art history brush because the current canvas size does not match that of the history state.";
pub const NO_SOURCE: &str = "Could not use the art history brush because no history state has been designated as the source for painting.";
pub const MULTICHANNEL: &str = "Could not use the art history brush because it paints only when either all default channels or any single channel is selected.";

/// The 16-bit text, shared with the hidden-target refusal. In the measured cases
/// ([`art_history_bits16_first`]) it replaces the Lock All and group alerts (#18505).
pub use photocraft_engine_core::hidden_target::ART_HISTORY_BITS16 as BITS16;

/// The command's precondition: a pixel layer, as the other retouching tools, with the alert text
/// when a group is active (the 16-bit text in the measured 16-bit case, #18505). An 8-bit
/// Multichannel document with every channel targeted passes, so the stroke can answer with
/// [`MULTICHANNEL`] (#18510).
pub(super) fn enabled(s: &Session) -> std::result::Result<(), String> {
    if inks_only_8_bit(s) && !crate::channel_cmds::edits_channel(s) {
        return Ok(());
    }
    super::has_pixel_layer(s).map_err(|why| match crate::active_layer_of(s) {
        Ok(l) if l.is_group() => if s.active().is_some_and(|st| art_history_bits16_first(&st.doc, l.id)) { BITS16 } else { GROUP }.into(),
        _ => why,
    })
}

/// The targeted layer's pixels can't be painted: a group's (also one with a mask, which the
/// precondition lets through for its mask), or Lock All or Lock Image Pixels, refused with the
/// alert texts. In the measured 16-bit cases (`art_history_bits16_first`), Lock All and a group take
/// the 16-bit text (#18505); everything else, such as Lock Image Pixels, keeps today's texts (not
/// measured). A layer-mask target refuses Lock All the same way as the pixels (#18337); Lock Image
/// Pixels on a mask, alpha channels and the Quick Mask keep the shared checks (not measured).
fn refuse_layer(s: &Session, id: Option<photocraft_doc::LayerId>, p: &Value) -> Result<()> {
    let (Some(id), Some(st)) = (id, s.active()) else { return Ok(()) };
    let Some(layer) = st.doc.layer(id) else { return Ok(()) };
    match crate::channel_cmds::target_of(p) {
        crate::channel_cmds::Target::Pixels => {}
        crate::channel_cmds::Target::Mask => {
            let measured = photocraft_engine_core::hidden_target::art_history_mask_measured(layer);
            return if measured && st.doc.effective_locks(id).all { Err(EngineError::Other(LOCKED.into())) } else { Ok(()) };
        }
        _ => return Ok(()),
    }
    let bits16 = art_history_bits16_first(&st.doc, id);
    if layer.is_group() {
        return Err(EngineError::Other(if bits16 { BITS16 } else { GROUP }.into()));
    }
    let locks = st.doc.effective_locks(id);
    if locks.all {
        return Err(EngineError::Other(if bits16 { BITS16 } else { LOCKED }.into()));
    }
    if locks.pixels {
        return Err(EngineError::Other(LOCKED.into()));
    }
    Ok(())
}

fn pixel_target(p: &Value) -> bool {
    crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Pixels
}

fn mask_target(p: &Value) -> bool {
    crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Mask
}

/// An 8-bit Multichannel image whose pixels live in its ink channels (other depths were not
/// measured and keep the earlier precondition).
fn inks_only_8_bit(s: &Session) -> bool {
    s.active().is_some_and(|st| st.doc.depth == photocraft_color::SampleType::U8 && st.doc.is_multichannel_inks_only())
}

/// True when the document is RGB, 16-bit and its only layer is a Background: the Art History
/// Brush's 16-bit alert wins over canvas-size and source-depth checks (#18504). Measured in RGB
/// only; other colour modes keep the earlier rule in [`refuse_format`].
fn sixteen_bit_background_only(doc: &photocraft_doc::Document) -> bool {
    use photocraft_color::{ColorMode, SampleType};
    doc.mode == ColorMode::Rgb && doc.depth == SampleType::U16 && doc.layer_count() == 1 && doc.background().is_some()
}

/// Whether a 16-bit stroke takes the 16-bit text rather than "not directly editable": an RGB
/// document whose only layer is a Background (#18504); other colour modes keep the earlier rule,
/// one layer and a source of the same depth (not measured).
fn sixteen_bit_text(doc: &photocraft_doc::Document, source: &photocraft_doc::Document) -> bool {
    if doc.mode == photocraft_color::ColorMode::Rgb { sixteen_bit_background_only(doc) } else { source.depth == doc.depth && doc.layer_count() == 1 }
}

/// The colour mode of the source the stroke would paint from, before any size check: the
/// canvas-size refusal leaves the 16-bit text to a source of the document's own mode (#18504; a
/// mode mismatch with another size is not measured, so it keeps the canvas-size text).
fn source_mode(st: &crate::DocState, p: &Value) -> Option<photocraft_color::ColorMode> {
    use crate::history_source_cmds::{parse, source, source_of};
    let src = parse(st, p, CMD).ok()?.or_else(|| source(st))?;
    source_of(st, src).map(|doc| doc.mode)
}

/// The source the stroke paints from, the History Brush's (the `state` or `snapshot` passed, else
/// the History panel's source, through the shared [`super::history_source`]), refused with the
/// alert texts: no source, then another canvas size (unless a 16-bit Background-only document
/// takes the 16-bit text, #18504), then another colour mode or a depth but 8 bits
/// ([`refuse_format`]), then a target layer the source state lacks. A layer mask or Quick Mask the
/// source lacks uses the "lacks a corresponding channel" text (#18337, #32243); alpha channel
/// targets keep today's texts (not measured).
fn source_surface(s: &Session, id: Option<photocraft_doc::LayerId>, p: &Value) -> Result<photocraft_raster::Surface> {
    use crate::history_source::{SourceRefusal, checked_source, paint_source};
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let pixels = pixel_target(p);
    // Only an enabled mask on a layer that is not a group takes the measured text (#18337).
    let mask = mask_target(p) && id.and_then(|id| st.doc.layer(id)).is_some_and(photocraft_engine_core::hidden_target::art_history_mask_measured);
    let doc = if pixels {
        match checked_source(st, p, CMD)? {
            Ok(doc) => doc,
            Err(SourceRefusal::NoSource) => return Err(EngineError::Other(NO_SOURCE.into())),
            Err(SourceRefusal::CanvasSize { .. }) => {
                // A lone 16-bit Background outranks the canvas-size alert (#18504).
                if sixteen_bit_background_only(&st.doc) && source_mode(st, p) == Some(st.doc.mode) {
                    return Err(EngineError::Other(
                        "Could not use the art history brush because it does not work with 16 bit per channel images (convert image to 8 bit per channel to edit)."
                            .into(),
                    ));
                }
                return Err(EngineError::Other(CANVAS_SIZE.into()));
            }
        }
    } else {
        paint_source(st, p, CMD)?
    };
    refuse_format(&st.doc, &doc, pixels)?;
    // The Art History Brush wasn't measured with Layer from Background (#12621): a source from
    // before that step still finds the converted layer under the Background's old id, as before.
    let id = id.map(|id| match st.id_before_layer_from_background(id) {
        Some(old) if pixels && doc.layer(id).is_none() && doc.layer(old).is_some() => old,
        _ => id,
    });
    super::history_source(s, id, p, CMD).map_err(|e| {
        if crate::history_source::read_source_target(&st.doc, &doc, id, p).is_err() {
            if pixels {
                EngineError::Other(LACKS_LAYER.into())
            } else if mask || crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::QuickMask {
                EngineError::Other(LACKS_CHANNEL.into())
            } else {
                e
            }
        } else {
            e
        }
    })
}

/// A Bitmap pixel stroke refuses before the source-mode comparison. An Indexed Color pixel stroke
/// checks the source mode first (#18506). Other mode and depth refusals keep their order (#12637).
/// A 16-bit document whose only layer is a Background always takes the 16-bit text (#18504).
fn refuse_format(doc: &photocraft_doc::Document, source: &photocraft_doc::Document, pixels: bool) -> Result<()> {
    use photocraft_color::{ColorMode, SampleType};
    let why = if pixels && doc.mode == ColorMode::Bitmap {
        "it does not work with Bitmap images (convert image to Grayscale mode to edit)."
    } else if source.mode != doc.mode {
        "the current color mode does not match that of the history state."
    } else if pixels && doc.mode == ColorMode::Indexed {
        "it cannot paint in the current color mode."
    } else {
        match doc.depth {
            SampleType::U8 => return Ok(()),
            SampleType::F32 => "it does not work with 32 bit per channel images (convert image to 8 or 16 bit per channel to edit).",
            SampleType::U16 if sixteen_bit_text(doc, source) => return Err(EngineError::Other(BITS16.into())),
            SampleType::U16 => "the pixel data for this layer is not directly editable.",
        }
    };
    Err(EngineError::Other(format!("Could not use the art history brush because {why}")))
}

/// The modes the Art History Brush's Mode list greys in an 8-bit Grayscale document, where a
/// stored one paints exactly like Normal (#18329, measured).
const GRAYSCALE_PAINTS_AS_NORMAL: [BlendMode; 4] = [BlendMode::Hue, BlendMode::Saturation, BlendMode::Color, BlendMode::Luminosity];

/// The modes the Mode list greys in a Lab document; the stroke refuses them (#18329, measured).
const LAB_REFUSES: [BlendMode; 2] = [BlendMode::Darken, BlendMode::Lighten];

/// Run `paint.artHistoryBrush`.
pub fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let _ = object(p)?;
    let active = s.active().ok_or(EngineError::NoDocument)?;
    let pts = points(p)?;
    if pts.len() > MAX_DABS {
        return Err(err("too many points"));
    }
    let size = finite_key(p, "size", s.tools.brush.size)?;
    if !size.is_finite() {
        return Err(err("invalid number"));
    }
    if size <= 0.0 || size > MAX_BRUSH_SIZE {
        return Err(err("stroke too large"));
    }
    let hardness = ranged(p, "hardness", s.tools.brush.hardness * 100.0, 0.0, 100.0)? / 100.0;
    // Apply the opt-in to hard RGB/8 pixel strokes. An older action without the option
    // keeps its original results even when the current brush has the toggle on.
    let rgb8_pixels = active.doc.mode == photocraft_color::ColorMode::Rgb && active.doc.depth == photocraft_color::SampleType::U8 && pixel_target(p);
    let pressure_opacity = p.get("pressureOpacity").and_then(Value::as_bool).unwrap_or(false) && hardness == 1.0 && rgb8_pixels;
    // Size follows pressure on RGB/8 pixel strokes, the measured case, soft tips included: the
    // tool's reset tip is soft (#18333). Other modes and depths keep the full size until measured.
    let pressure_size = p.get("pressureSize").and_then(Value::as_bool).unwrap_or(false) && rgb8_pixels;
    let pressure_for = art_history::PressureFor { size: pressure_size, opacity: pressure_opacity };
    let opacity = ranged(p, "opacity", 100.0, 0.0, 100.0)? / 100.0;
    let flow = ranged(p, "flow", 100.0, 0.0, 100.0)? / 100.0;
    // Area takes 0..500 px, as the reference's field does (#12630).
    let area = ranged(p, "area", 50.0, 0.0, 500.0)?;
    // Percent of the channel range; 0 (paint everywhere) is the default, as in Photoshop.
    let tolerance = ranged(p, "tolerance", 0.0, 0.0, 100.0)? / 100.0;
    let style = style_of(p)?;
    let stroke_seed = stroke_seed(p)?;
    // The stamp mixes the source in by coverage, so only Normal is right elsewhere; other modes
    // need a stroke buffer (blending each dab with the already-mixed result rings every dab edge).
    // Hue, Saturation, Color and Luminosity work on a Lab or CMYK document's own channels (#18330).
    let mode = blend_param(p, CMD)?;
    let blend = s.active().and_then(|st| NativeBlend::new(mode, st.doc.mode));
    if mode != BlendMode::Normal && blend.is_none() {
        // #18329, measured: in an 8-bit Grayscale document the Mode list greys the four
        // colour-only modes, and a stroke stored with one of them gives the same pixels as
        // Normal. The stamp already mixes by coverage, which is Normal, so the mode is simply
        // taken as Normal there. In a Lab document the rows the list greys (Darken, Lighten)
        // are refused with a message that names the mode; what they would paint is not measured.
        // The measured documents are both 8-bit: a 16-bit Lab document keeps today's refusal.
        let st = s.active().ok_or(EngineError::NoDocument)?;
        let eight_bit = st.doc.depth == photocraft_color::SampleType::U8;
        if eight_bit && st.doc.mode == photocraft_color::ColorMode::Grayscale && GRAYSCALE_PAINTS_AS_NORMAL.contains(&mode) {
            // Paint as Normal: nothing else to do.
        } else if eight_bit && st.doc.mode == photocraft_color::ColorMode::Lab && LAB_REFUSES.contains(&mode) {
            return Err(err(format!("{} is unavailable for the Art History Brush in this color mode", mode.label())));
        } else {
            return Err(err("only the Normal mode is supported"));
        }
    }
    let (stroke, id) = parse_brush(s, p, CMD)?;
    // Only the tip itself counts here, and a stored tip that cannot be loaded does not stop the stroke:
    // as with the Brush, it keeps painting with its preview (`TipShape::bitmap`), also with no preset store.
    let mut brush = BrushSettings { dual_brush: Default::default(), texture: Default::default(), ..stroke.brush };
    let _ = s.load_brush_tips(&mut brush);
    let shape = tip_shape(&brush, size, pressure_size);
    // Spacing counts from the short axis of a flattened tip, as with the Brush.
    let across = if brush.spacing_enabled { brush.roundness.clamp(0.01, 1.0) } else { 1.0 };
    let tip = Tip { size, spacing: brush.spacing, across };
    // The four modes mix a pixel's channels together: a mask or one targeted channel has nothing
    // to mix, and was not measured, so it refuses instead of painting as Normal.
    // A single selected colour component (`target: {"color": i}` or one component of the Channels panel) is one channel too.
    let components = crate::color_channels::target(s, p)?;
    let one_component = components.as_ref().is_some_and(|c| c.len() == 1);
    // Masks, alpha channels, the Quick Mask and strokes on some of the colour channels were not
    // measured: Tolerance compares them with the source alone, and a see-through source leaves
    // their stroke colour see-through.
    let white = s
        .active()
        .filter(|st| pixel_target(p) && components.as_ref().is_none_or(|c| c.len() == crate::channel_cmds::color_count(&st.doc)))
        .and_then(|st| mode_white(st.doc.mode));
    if blend.is_some() && (!pixel_target(p) || one_component) {
        return Err(err("only the Normal mode is supported on a single channel or a mask"));
    }
    // The params carry the Channels panel's target by now: none means every ink channel.
    if pixel_target(p) && inks_only_8_bit(s) {
        return Err(EngineError::Other(MULTICHANNEL.into()));
    }
    refuse_layer(s, id, p)?;
    // Compare document modes: the pixel format reads Indexed and Multichannel as RGB (#12826).
    let src_surface = source_surface(s, id, p)?;
    // Truncating a huge row index only changes the seed.
    let seed = RNG_SEED ^ stroke_seed ^ p.get("state").and_then(Value::as_u64).map_or(0, |i| i as u32);
    // The generator follows the level lines of the source's brightness inside the canvas (#18336).
    let canvas = s.active().ok_or(EngineError::NoDocument)?.doc.bounds();
    let light = |x: f32, y: f32| {
        let (px, py) = (x.floor(), y.floor());
        if !(px.is_finite() && py.is_finite()) {
            return None;
        }
        let (px, py) = (px as i32, py as i32);
        if px < canvas.x0 || py < canvas.y0 || px >= canvas.x1 || py >= canvas.y1 {
            return None;
        }
        let [r, g, b, _] = src_surface.rgba(px, py);
        Some(0.299 * r + 0.587 * g + 0.114 * b)
    };
    let generated = art_history::generate_strokes(&pts, tip, area, style, seed, pressure_for, light).map_err(|e| match e {
        StampError::TooLarge => err("stroke too large"),
        _ => err("no stroke points"),
    })?;
    let (dabs, strokes) = (generated.dabs, generated.strokes);
    if dabs.is_empty() || strokes.is_empty() {
        return Err(err("no stroke points"));
    }
    let mut bounds = union_bounds(&dabs, &shape)?;
    // The stamp reads each dab's bounds plus one pixel for bilinear sampling, and a stroke's
    // colour a few pixels around its start, so only that margin counts against the coverage limit.
    let mut outer = bounds.inflate(4);
    let too_large = |r: Rect| r.is_empty() || (r.width() as u64).saturating_mul(r.height() as u64) > MAX_COVERAGE;
    if too_large(outer) {
        // Strokes reach out from a large tip: what lies beyond the canvas is not painted. That can
        // leave nothing of strokes beside the canvas, which paint nothing (#27170).
        outer = outer.intersect(&canvas);
        bounds = bounds.intersect(&outer);
        if !bounds.is_empty() && too_large(outer) {
            return Err(err("stroke too large"));
        }
    }

    // A stroke that writes nothing even at tolerance 0 (wholly outside the selection, locked
    // transparency) is a quiet no-op; one the tolerance alone holds back adds an unchanged state (#12636),
    // and so does one on the pasteboard (#27170).
    let on_canvas = |&[x, y, _]: &[f32; 3]| canvas.contains(x.floor() as i32, y.floor() as i32);
    let on_pasteboard = !pts.iter().any(on_canvas);
    // `pasteboardState: false`: a stroke that writes nothing adds no state, also when the tolerance alone holds it
    // back. The caller judges the pointer's own path: a held press adds stroke starts that can lie on the canvas.
    let stateless = p.get("pasteboardState").and_then(Value::as_bool) == Some(false);
    let mut nothing_written = false;
    let dmg = run_stroke(s, "Art History Brush", id, p, |doc, surf, sel, lock| {
        // Not measured with a selection or Lock Transparency, which the Background always has.
        let adds_state = on_pasteboard && !stateless && sel.is_none() && (!lock || id.is_some_and(|id| doc.is_background(id)));
        let fmt = surf.format();
        // Only the tiles the stamp reads are converted (#11594).
        let src = super::heal::source_in_format(src_surface.clone(), fmt, outer);
        if src.channels() != surf.channels() {
            return Err(err("source and destination do not match"));
        }
        let mut dest = Region::read(surf, outer);
        // A stroke's colour is averaged from the source's pixels on the canvas only: a stroke
        // that starts beyond its edge takes the colour of the canvas pixels near it, and one with
        // none near it paints nothing (#18336, not measured).
        let src_rect = outer.intersect(&canvas);
        if src_rect.is_empty() {
            if adds_state {
                return Ok(Rect::EMPTY);
            }
            nothing_written = true;
            return Err(err("the stroke changed no pixel"));
        }
        let src_reg = Region::read(&src, src_rect);
        if dest.ch != src_reg.ch {
            return Err(err("source and destination do not match"));
        }
        let sel_mask = selection_mask(sel, outer);
        let n = stamp_region(
            &mut dest,
            &src_reg,
            &dabs,
            &strokes,
            &shape,
            hardness,
            opacity,
            flow,
            tolerance,
            sel_mask.as_deref(),
            lock,
            alpha_index(&fmt),
            white,
            blend,
        )?;
        if n == 0 {
            // `dest` is unchanged, so the same stroke at tolerance 0 tells whether it would paint.
            if adds_state
                || !stateless
                    && tolerance > 0.0
                    && stamp_region(
                        &mut dest,
                        &src_reg,
                        &dabs,
                        &strokes,
                        &shape,
                        hardness,
                        opacity,
                        flow,
                        0.0,
                        sel_mask.as_deref(),
                        lock,
                        alpha_index(&fmt),
                        white,
                        blend,
                    )? > 0
            {
                return Ok(Rect::EMPTY);
            }
            nothing_written = true;
            return Err(err("the stroke changed no pixel"));
        }
        dest.write(surf);
        Ok(bounds)
    });
    let dmg = match dmg {
        Err(_) if nothing_written => return Ok(json!({ "damage": Value::Null })),
        r => r?,
    };
    Ok(json!({ "damage": if dmg.is_empty() { Value::Null } else { damage_json(dmg) } }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_color::ColorMode;
    use photocraft_doc::LayerContent;
    use serde_json::json;

    fn session(w: u32, h: u32, depth: u64, mode: &str) -> Session {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": w, "height": h, "depth": depth, "mode": mode})).unwrap();
        s
    }

    fn rgba(s: &Session, x: i32, y: i32) -> [f32; 4] {
        let d = s.active().unwrap();
        d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y)
    }

    fn paint_layer(s: &mut Session, f: impl Fn(i32, i32) -> [f32; 4]) {
        s.edit("setup", |doc, active| {
            let b = doc.bounds();
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            let fmt = surf.format();
            let mut data = Vec::new();
            for y in b.y0..b.y1 {
                for x in b.x0..b.x1 {
                    data.extend(photocraft_raster::from_rgba(&fmt, f(x, y)));
                }
            }
            surf.write_region(b, &data);
            Ok(())
        })
        .unwrap();
    }

    fn stroke(s: &mut Session, extra: Value) -> std::result::Result<Value, EngineError> {
        let mut p = json!({"points": [[8, 16], [40, 16]], "size": 12, "hardness": 100, "area": 50, "tolerance": 0, "style": "tightMedium"});
        if let Some(map) = extra.as_object() {
            for (k, v) in map {
                p[k] = v.clone();
            }
        }
        s.execute("paint.artHistoryBrush", p)
    }

    /// 8-bit only: other depths are refused (#12637).
    #[test]
    fn restores_open_state_in_8_bit_modes_and_undoes() {
        for (depth, mode) in [(8u64, "rgb"), (8, "gray")] {
            let mut s = session(48, 32, depth, mode);
            paint_layer(&mut s, |_, _| [0.1, 0.8, 0.2, 1.0]);
            s.execute("edit.fill", json!({"color": "#2030c0"})).unwrap();
            let before = rgba(&s, 20, 16);
            stroke(&mut s, json!({"state": 1})).unwrap();
            let after = rgba(&s, 20, 16);
            if mode == "gray" {
                assert!(after[0] > before[0] + 0.1, "restored lighter gray {depth}: before {before:?} after {after:?}");
            } else {
                assert!(before[2] > 0.5, "{mode} {depth} {before:?}");
                assert!(after[1] > after[2], "restored green {mode} {depth}: {after:?}");
            }
            let steps = s.active().unwrap().history.past_len();
            stroke(&mut s, json!({"style": "looseCurl"})).unwrap();
            assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "one mouse-up = one step");
            assert!(s.undo());
            assert!(s.undo());
            let undone = rgba(&s, 20, 16);
            for c in 0..3 {
                assert!((undone[c] - before[c]).abs() < 0.05, "undo {mode} {depth}");
            }
            assert!(s.redo());
        }
    }

    #[test]
    fn default_tolerance_paints_a_moderate_history_edit() {
        let mut s = session(48, 32, 8, "rgb");
        paint_layer(&mut s, |_, _| [0.5, 0.5, 0.5, 1.0]);
        paint_layer(&mut s, |_, _| [0.6, 0.6, 0.6, 1.0]);
        let steps = s.active().unwrap().history.past_len();
        let p = json!({"points": [[8, 16], [40, 16]], "size": 12, "hardness": 100, "style": "tightMedium", "state": 1});
        s.execute("paint.artHistoryBrush", p).unwrap();
        assert_eq!(s.active().unwrap().history.past_len(), steps + 1);
        assert!(rgba(&s, 24, 16)[0] < 0.55, "{:?}", rgba(&s, 24, 16));
    }

    #[test]
    fn stroke_under_the_tolerance_records_an_unchanged_step() {
        let mut s = session(48, 32, 8, "rgb");
        paint_layer(&mut s, |_, _| [0.5, 0.5, 0.5, 1.0]);
        paint_layer(&mut s, |_, _| [0.6, 0.6, 0.6, 1.0]);
        let steps = s.active().unwrap().history.past_len();
        let r = stroke(&mut s, json!({"state": 1, "tolerance": 50})).unwrap();
        assert!(r["damage"].is_null(), "{r}");
        assert_eq!(s.active().unwrap().history.past_len(), steps + 1);
        assert_eq!(s.active().unwrap().history.undo_label(), Some("Art History Brush"));
        assert!((rgba(&s, 24, 16)[0] - 0.6).abs() < 0.01);
    }

    #[test]
    fn large_brush_click_is_not_too_large() {
        let mut s = session(2600, 2600, 8, "rgb");
        s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
        s.execute("edit.fill", json!({"color": "#00ff00"})).unwrap();
        for (style, size) in [("looseCurl", 2000), ("tightMedium", 2400)] {
            let r = stroke(&mut s, json!({"state": 1, "points": [[1300, 1300]], "size": size, "style": style}));
            assert!(r.is_ok(), "{style} size {size}: {r:?}");
        }
    }

    #[test]
    fn state_one_uses_that_snapshot() {
        let mut s = session(40, 24, 8, "rgb");
        s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
        s.execute("edit.fill", json!({"color": "#00ff00"})).unwrap();
        stroke(&mut s, json!({"state": 1, "points": [[4, 12], [20, 12]], "size": 10})).unwrap();
        let p = rgba(&s, 10, 12);
        assert!(p[0] > 0.9 && p[1] < 0.2, "state 1 is red, got {p:?}");
    }

    /// With no `state`, the brush paints from the History panel's source, like the History Brush.
    #[test]
    fn paints_from_the_history_panel_source() {
        let mut s = session(40, 24, 8, "rgb");
        s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
        s.execute("edit.fill", json!({"color": "#00ff00"})).unwrap();
        s.execute("history.setSource", json!({"state": 1})).unwrap();
        s.execute("paint.artHistoryBrush", json!({"points": [[4, 12], [30, 12]], "size": 10, "hardness": 100})).unwrap();
        let p = rgba(&s, 12, 12);
        assert!(p[0] > 0.9 && p[1] < 0.2, "the source row is red, got {p:?}");
    }

    /// A source of another canvas size is refused, not painted shifted.
    #[test]
    fn a_source_of_another_canvas_size_is_refused() {
        let mut s = session(40, 24, 8, "rgb");
        s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
        s.execute("image.canvasSize", json!({"width": 60, "height": 30, "anchor": "center"})).unwrap();
        let steps = s.active().unwrap().history.past_len();
        let e = stroke(&mut s, json!({"state": 1})).unwrap_err().to_string();
        assert!(e.contains("canvas size"), "{e}");
        assert_eq!(s.active().unwrap().history.past_len(), steps);
    }

    /// A stroke that writes nothing (wholly outside the selection, or on transparent pixels
    /// with Lock Transparency) does nothing, unlike one the tolerance holds back: no error, no
    /// History step.
    #[test]
    fn a_stroke_that_writes_nothing_is_a_quiet_no_op() {
        let mut s = session(48, 32, 8, "rgb");
        s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
        s.execute("edit.fill", json!({"color": "#0000ff"})).unwrap();
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 4})).unwrap();
        let steps = s.active().unwrap().history.past_len();
        // One dab far from the selection: a burst of generated strokes reaches across this small
        // document (#18336).
        let r = stroke(&mut s, json!({"state": 1, "points": [[40, 16]], "area": 0, "style": "dab"})).unwrap();
        assert!(r["damage"].is_null(), "{r}");
        assert_eq!(s.active().unwrap().history.past_len(), steps);
        assert!(rgba(&s, 24, 16)[2] > 0.9, "still blue");

        let mut s = session(48, 32, 8, "rgb");
        s.execute("layer.new.layer", json!({})).unwrap();
        s.edit("lock", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().locks.transparency = true;
            Ok(())
        })
        .unwrap();
        let steps = s.active().unwrap().history.past_len();
        // Row 1: the new, transparent layer.
        let r = stroke(&mut s, json!({"state": 1})).unwrap();
        assert!(r["damage"].is_null(), "{r}");
        assert_eq!(s.active().unwrap().history.past_len(), steps);
    }

    #[test]
    fn only_the_normal_mode_paints() {
        let mut s = session(48, 32, 8, "rgb");
        paint_layer(&mut s, |_, _| [1.0, 1.0, 1.0, 1.0]);
        paint_layer(&mut s, |_, _| [0.5, 0.5, 0.5, 1.0]);
        let steps = s.active().unwrap().history.past_len();
        // Multiply by a white source would leave the grey as it is, but blending each dab with the
        // already-mixed result darkened every dab edge: refused until a stroke buffer exists.
        assert!(stroke(&mut s, json!({"state": 1, "mode": "multiply"})).is_err());
        assert_eq!(s.active().unwrap().history.past_len(), steps);
        assert!((rgba(&s, 24, 16)[0] - 0.5).abs() < 0.01);
        stroke(&mut s, json!({"state": 1, "mode": "normal"})).unwrap();
        assert!(rgba(&s, 24, 16)[0] > 0.9, "{:?}", rgba(&s, 24, 16));
    }

    /// #18329 (measured): in an 8-bit Grayscale document the four colour-only modes are greyed in
    /// the tool's Mode list, and a stroke stored with one of them paints exactly like Normal. The
    /// reference application leaves 199 for a base of 60 with a source of 200 and 129 for a base of
    /// 70 with a source of 129; this stamp restores the source there, as its Normal stroke does.
    #[test]
    fn a_grayscale_stroke_paints_the_four_colour_modes_as_normal() {
        let row = |mode: &str| {
            let mut s = session(48, 32, 8, "gray");
            paint_layer(&mut s, |_, _| [200.0 / 255.0, 200.0 / 255.0, 200.0 / 255.0, 1.0]);
            paint_layer(&mut s, |_, _| [60.0 / 255.0, 60.0 / 255.0, 60.0 / 255.0, 1.0]);
            let extra = if mode == "normal" { json!({ "state": 1 }) } else { json!({ "state": 1, "mode": mode }) };
            stroke(&mut s, extra).unwrap();
            (8..41).map(|x| (rgba(&s, x, 16)[0] * 255.0).round() as u8).collect::<Vec<u8>>()
        };
        let normal = row("normal");
        for mode in ["hue", "saturation", "color", "luminosity"] {
            assert_eq!(row(mode), normal, "{mode} paints the same pixels as Normal");
        }
        // The reference application's stroke leaves 199 there; this stamp's coverage restores the
        // source exactly, which is what its Normal stroke does on main and what this change keeps.
        assert!(normal.iter().take(30).all(|v| *v == 200), "the covered pixels read back the source: {normal:?}");
    }

    /// #18329 (measured): the same as Normal for a lighter source inside the stroke.
    #[test]
    fn a_grayscale_colour_mode_stroke_matches_normal_with_a_milder_source() {
        let row = |mode: &str| {
            let mut s = session(48, 32, 8, "gray");
            paint_layer(&mut s, |_, _| [129.0 / 255.0, 129.0 / 255.0, 129.0 / 255.0, 1.0]);
            paint_layer(&mut s, |_, _| [70.0 / 255.0, 70.0 / 255.0, 70.0 / 255.0, 1.0]);
            let extra = if mode == "normal" { json!({ "state": 1 }) } else { json!({ "state": 1, "mode": mode }) };
            stroke(&mut s, extra).unwrap();
            (8..41).map(|x| (rgba(&s, x, 16)[0] * 255.0).round() as u8).collect::<Vec<u8>>()
        };
        let normal = row("normal");
        for mode in ["hue", "luminosity"] {
            assert_eq!(row(mode), normal, "{mode} paints the same pixels as Normal");
        }
        assert!(normal.contains(&129), "base 70 with a source of 129 gives 129: {normal:?}");
    }

    /// #18329 (measured): the automation interface matches the greyed list — in a Lab document
    /// Darken and Lighten are refused with a message naming the mode.
    #[test]
    fn a_lab_document_refuses_darken_and_lighten() {
        let mut s = session(48, 32, 8, "lab");
        paint_layer(&mut s, |_, _| [0.6, 0.4, 0.5, 1.0]);
        paint_layer(&mut s, |_, _| [0.3, 0.2, 0.7, 1.0]);
        for mode in ["darken", "lighten"] {
            let r = stroke(&mut s, json!({ "state": 1, "mode": mode }));
            let e = r.err().unwrap_or_else(|| panic!("{mode} is refused in Lab"));
            let text = format!("{e}");
            assert!(text.contains(mode_capitalised(mode)), "{mode} names the refused mode: {text}");
            assert!(text.contains("color mode"), "{mode} says why: {text}");
        }
        // The rows the Lab list keeps enabled are still refused as they are today.
        assert!(stroke(&mut s, json!({ "state": 1, "mode": "multiply" })).is_err(), "an unpainted mode stays refused");
    }

    fn mode_capitalised(mode: &str) -> &'static str {
        match mode {
            "darken" => "Darken",
            _ => "Lighten",
        }
    }

    /// Not measured cases keep today's refusal: a blend mode the Grayscale list keeps enabled, a
    /// Grayscale document that is not 8-bit, a Lab document that is not 8-bit (Lab was only
    /// measured at 8 bits), and RGB. The mode check runs before the depth alert either way.
    #[test]
    fn other_documents_and_rows_keep_the_normal_only_message() {
        for (depth, mode, blend) in [(8u64, "gray", "darken"), (16, "gray", "hue"), (8, "rgb", "luminosity"), (16, "lab", "darken")] {
            let mut s = session(48, 32, depth, mode);
            paint_layer(&mut s, |_, _| [0.8, 0.8, 0.8, 1.0]);
            paint_layer(&mut s, |_, _| [0.2, 0.2, 0.2, 1.0]);
            let text = format!("{}", stroke(&mut s, json!({ "state": 1, "mode": blend })).expect_err("refused"));
            assert!(text.contains("only the Normal mode is supported"), "{mode} {depth} {blend}: {text}");
        }
    }

    /// Total absolute difference of the layer from `before` (a row of pixels across the stroke).
    fn row_diff(s: &Session, before: &[[f32; 4]]) -> f32 {
        before.iter().enumerate().map(|(i, b)| (0..4).map(|c| (rgba(s, 8 + i as i32, 16)[c] - b[c]).abs()).sum::<f32>()).sum()
    }

    /// The stroke's Opacity scales how far it restores the source; omitted = 100.
    #[test]
    fn opacity_scales_the_stroke() {
        let setup = || {
            let mut s = session(48, 32, 8, "rgb");
            s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
            s.execute("edit.fill", json!({"color": "#0000ff"})).unwrap();
            s
        };
        let row = |s: &Session| (8..41).map(|x| rgba(s, x, 16)).collect::<Vec<_>>();
        let diff = |extra: Value| {
            let mut s = setup();
            let before = row(&s);
            stroke(&mut s, extra).unwrap();
            row_diff(&s, &before)
        };
        let none = diff(json!({"state": 1, "opacity": 0}));
        let half = diff(json!({"state": 1, "opacity": 50}));
        let full = diff(json!({"state": 1, "opacity": 100}));
        let omitted = diff(json!({"state": 1}));
        assert_eq!(none, 0.0, "opacity 0 leaves the pixels alone");
        assert!(half > 0.0 && half < full, "half {half} full {full}");
        assert_eq!(omitted, full, "omitted opacity is 100");
    }

    #[test]
    fn opacity_out_of_range_is_an_error() {
        let mut s = session(32, 24, 8, "rgb");
        paint_layer(&mut s, |_, _| [0.2, 0.3, 0.4, 1.0]);
        for bad in [json!(150), json!(-1)] {
            assert!(stroke(&mut s, json!({"state": 1, "opacity": bad})).is_err());
        }
    }

    #[test]
    fn bad_params_are_errors() {
        let mut s = session(32, 24, 8, "rgb");
        paint_layer(&mut s, |_, _| [0.2, 0.3, 0.4, 1.0]);
        assert!(s.execute("paint.artHistoryBrush", json!([])).is_err());
        assert!(s.execute("paint.artHistoryBrush", json!({})).is_err());
        assert!(s.execute("paint.artHistoryBrush", json!({"points": []})).is_err());
        assert!(
            s.execute("paint.artHistoryBrush", json!({"points": [[0, 0]], "style": "nope"})).unwrap_err().to_string().contains("unknown Art History style")
        );
        assert!(s.execute("paint.artHistoryBrush", json!({"points": [[0, 0]], "state": 99})).is_err());
        assert!(s.execute("paint.artHistoryBrush", json!({"points": [[0, 0]], "state": u64::MAX})).is_err());
        assert!(s.execute("paint.artHistoryBrush", json!({"points": [[0, 0]], "area": -1})).is_err());
        assert!(s.execute("paint.artHistoryBrush", json!({"points": [[0, 0]], "size": "nan"})).is_err());
        let many: Vec<[f32; 2]> = (0..10_000).map(|i| [i as f32, 0.0]).collect();
        assert!(s.execute("paint.artHistoryBrush", json!({"points": many})).unwrap_err().to_string().contains("too many points"));
        assert!(s.execute("paint.artHistoryBrush", json!({"points": [[5, 5]], "size": 8000})).unwrap_err().to_string().contains("stroke too large"));
        assert!(!crate::session().is_enabled("paint.artHistoryBrush"));
        assert!(crate::commands::find("paint.artHistoryBrush").is_some());
    }

    #[test]
    fn pixel_lock_and_type_layer_error() {
        let mut s = session(24, 24, 8, "rgb");
        s.execute("layer.setProps", json!({"locks": {"pixels": true}})).unwrap();
        let e = stroke(&mut s, json!({})).unwrap_err().to_string();
        assert!(e.contains("locked"), "{e}");
        s.execute("layer.setProps", json!({"locks": {"pixels": false}})).unwrap();
        s.execute("type.create", json!({"x": 8, "y": 16, "text": "Hi", "size": 12})).unwrap();
        assert!(stroke(&mut s, json!({})).is_err());
        let kind = s.active().and_then(|d| d.active_layer.and_then(|id| d.doc.layer(id))).map(|l| matches!(l.content, LayerContent::Text(_)));
        assert_eq!(kind, Some(true));
    }

    #[test]
    fn cmyk_does_not_panic() {
        let mut s = session(32, 24, 8, "cmyk");
        paint_layer(&mut s, |_, _| [0.2, 0.3, 0.4, 1.0]);
        s.execute("edit.fill", json!({"color": "#404040"})).ok();
        let _ = stroke(&mut s, json!({"tolerance": 0}));
        assert_eq!(s.active().unwrap().doc.mode, ColorMode::Cmyk);
    }

    #[test]
    fn command_is_registered() {
        crate::install().unwrap();
        let spec = crate::commands::find("paint.artHistoryBrush").expect("registered");
        assert_eq!(spec.label, "Art History Brush");
        assert!(spec.params.contains("style"));
        assert!(spec.journal);
        assert!(!crate::session().is_enabled("paint.artHistoryBrush"));
        let s = session(16, 16, 8, "rgb");
        assert!(s.is_enabled("paint.artHistoryBrush"));
    }
}

#[cfg(test)]
#[path = "art_history_noop_state_tests.rs"]
mod art_history_noop_state_tests;

#[cfg(test)]
#[path = "art_history_mode_mismatch_tests.rs"]
mod art_history_mode_mismatch_tests;

#[cfg(test)]
#[path = "art_history_depth_tests.rs"]
mod art_history_depth_tests;

#[cfg(test)]
#[cfg(test)]
#[path = "art_history_16bit_background_tests.rs"]
mod art_history_16bit_background_tests;

#[cfg(test)]
#[path = "art_history_16bit_layer_refusal_tests.rs"]
mod art_history_16bit_layer_refusal_tests;

#[cfg(test)]
#[path = "art_history_indexed_bitmap_tests.rs"]
mod art_history_indexed_bitmap_tests;

#[cfg(test)]
#[path = "art_history_refusal_tests.rs"]
mod refusal_tests;

#[cfg(test)]
#[path = "art_history_multichannel_tests.rs"]
mod art_history_multichannel_tests;

#[cfg(test)]
#[path = "art_history_mask_refusal_tests.rs"]
mod art_history_mask_refusal_tests;

#[cfg(test)]
#[path = "art_history_hsl_lab_cmyk_tests.rs"]
mod art_history_hsl_lab_cmyk_tests;

#[cfg(test)]
#[path = "art_history_transparent_source_tests.rs"]
mod art_history_transparent_source_tests;

#[cfg(test)]
#[path = "art_history_pasteboard_state_tests.rs"]
mod art_history_pasteboard_state_tests;

#[cfg(test)]
#[path = "art_history_near_white_tests.rs"]
mod art_history_near_white_tests;

#[cfg(test)]
#[path = "art_history_spacing_tests.rs"]
mod art_history_spacing_tests;

#[cfg(test)]
#[path = "art_history_tip_shape_tests.rs"]
mod art_history_tip_shape_tests;
