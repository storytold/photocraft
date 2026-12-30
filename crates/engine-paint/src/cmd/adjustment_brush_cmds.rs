//! The Adjustment Brush Tool (#12519): painting on the image makes an adjustment layer whose mask
//! is what was painted, or paints into the mask of the active adjustment layer of the chosen kind.
//! The kinds it offers, which of them a document's colour mode and bit depth grey out, and the
//! starting values a new layer gets, as measured in the reference application.

use photocraft_doc::{Adjustment, ColorMode, Document, Layer, LayerContent, LayerMask, SampleType};
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::commands::adjustment_kind;
use crate::commands::{mask_at_depth, selection_mask};
use crate::{EngineError, Result, Session};

const CMD: &str = "paint.adjustmentBrush";

/// The task bar's "Add new adjustment": a new layer of an entry's kind, with nothing painted yet.
pub const ADD_LAYER: &str = "paint.adjustmentBrush.addLayer";

/// The history state of a stroke that makes the layer.
pub const NEW_LAYER_LABEL: &str = "New Adjustment Layer";
/// The history state of a stroke into an existing adjustment layer's mask.
pub const STROKE_LABEL: &str = "Adjustment Brush";

/// The alert a stroke on an Indexed Color document shows; nothing changes.
pub const INDEXED_ALERT: &str = "Could not complete your request because the tool does not work with Indexed Color images. Please convert the image to RGB or another supported mode before using.";

/// The error of a stroke with an adjustment layer of the chosen kind active that has no layer mask; nothing changes.
pub const NO_MASK_ERROR: &str = "The active adjustment layer has no layer mask to paint on. Add a layer mask first.";

/// One entry of the options bar's Adjustment dropdown: the kind id (the `layer.newAdjustmentLayer`
/// suffix for the kinds that exist), its label, and whether a separator follows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub kind: &'static str,
    pub label: &'static str,
    pub separator_after: bool,
}

const fn entry(kind: &'static str, label: &'static str, separator_after: bool) -> Entry {
    Entry { kind, label, separator_after }
}

/// The dropdown in the reference application's order, separators after Grain, Exposure and
/// Selective Color.
pub const ENTRIES: [Entry; 18] = [
    entry("light", "Light", false),
    entry("colorVibrance", "Color and vibrance", false),
    entry("clarityDehaze", "Clarity and dehaze", false),
    entry("grain", "Grain", true),
    entry("levels", "Levels", false),
    entry("curves", "Curves", false),
    entry("exposure", "Exposure", true),
    entry("hueSaturation", "Hue/Saturation", false),
    entry("colorBalance", "Color Balance", false),
    entry("blackWhite", "Black & White", false),
    entry("photoFilter", "Photo Filter", false),
    entry("channelMixer", "Channel Mixer", false),
    entry("colorLookup", "Color Lookup", false),
    entry("selectiveColor", "Selective Color", true),
    entry("invert", "Invert", false),
    entry("posterize", "Posterize", false),
    entry("threshold", "Threshold", false),
    entry("gradientMap", "Gradient Map", false),
];

/// Can the Light entry make its layer in a document of `mode` and `depth`: a Light layer where one exists
/// ([`Adjustment::holds_light`]), a classic Brightness/Contrast layer in Grayscale, CMYK, Lab and 32 bit RGB.
/// Bitmap, Duotone and Multichannel were not measured and stay greyed.
fn makes_light(mode: ColorMode, depth: SampleType) -> bool {
    Adjustment::holds_light(mode, depth)
        || matches!((mode, depth), (ColorMode::Rgb, SampleType::F32) | (ColorMode::Grayscale | ColorMode::Cmyk | ColorMode::Lab, _))
}

/// Is `kind` an entry that can't make its layer in this document because PhotoCraft lacks it? Only Light is, in part.
fn not_available_yet(kind: &str, mode: ColorMode, depth: SampleType) -> bool {
    kind == "light" && !makes_light(mode, depth)
}

/// The adjustment id `adjust_params::from_params` knows for the entry `kind`. The entry ids follow
/// the reference application's labels; "Color and vibrance" is today's Vibrance layer (#8667 will
/// give it temperature and tint).
fn params_kind(kind: &str) -> &str {
    match kind {
        "colorVibrance" => "vibrance",
        other => other,
    }
}

/// The entry the tool starts on: the reference application's default (Light) while it is
/// available, else the first enabled entry.
pub const DEFAULT_KIND: &str = "light";

/// The entry with id `kind`.
pub fn entry_of(kind: &str) -> Option<&'static Entry> {
    ENTRIES.iter().find(|e| e.kind == kind)
}

/// Is `kind` offered (not greyed) in a document of `mode` and `depth`? Indexed Color refuses
/// the stroke as a whole ([`INDEXED_ALERT`]), so its entries stay as RGB's. Bitmap, Duotone and
/// Multichannel were not measured and grey nothing extra, except that Clarity and dehaze and Grain stay greyed there.
pub fn enabled_in(kind: &str, mode: ColorMode, depth: SampleType) -> bool {
    if entry_of(kind).is_none() || not_available_yet(kind, mode, depth) {
        return false;
    }
    // Color and vibrance (today's Vibrance layer) greys in 32 bit RGB, Grayscale, CMYK and Lab.
    // Gated on exactly that: the unmeasured modes do not grey it, also not at 32 bit.
    if kind == "colorVibrance"
        && (mode == ColorMode::Rgb && depth == SampleType::F32 || matches!(mode, ColorMode::Grayscale | ColorMode::Cmyk | ColorMode::Lab))
    {
        return false;
    }
    // Clarity and dehaze and Grain are offered in 8 and 16 bit RGB only (#25442), and in Indexed, whose entries stay as RGB's.
    if matches!(kind, "clarityDehaze" | "grain") && (depth == SampleType::F32 || !matches!(mode, ColorMode::Rgb | ColorMode::Indexed)) {
        return false;
    }
    let greyed: &[&str] = match mode {
        ColorMode::Grayscale => &["hueSaturation", "colorBalance", "blackWhite", "photoFilter", "channelMixer", "colorLookup", "selectiveColor"],
        ColorMode::Cmyk => &["exposure", "blackWhite"],
        ColorMode::Lab => &["exposure", "blackWhite", "channelMixer", "selectiveColor"],
        _ => &[],
    };
    let float: &[&str] = if depth == SampleType::F32 { &["invert", "posterize", "threshold", "gradientMap"] } else { &[] };
    !greyed.contains(&kind) && !float.contains(&kind)
}

/// Is `kind` offered in the active document? As [`enabled_in`], and Light also while a stroke would paint
/// into the active Brightness/Contrast layer: that needs no new layer, so it works in every document.
pub fn offered_now(s: &Session, kind: &str) -> bool {
    s.active().is_some_and(|st| enabled_in(kind, st.doc.mode, st.doc.depth)) || kind == "light" && paints_active(s, kind)
}

/// The kind the dropdown shows when `kind` is greyed in this document: `kind` itself when it is
/// offered, else the first offered entry.
pub fn offered_kind(kind: &str, mode: ColorMode, depth: SampleType) -> &str {
    if enabled_in(kind, mode, depth) {
        return kind;
    }
    ENTRIES.iter().map(|e| e.kind).find(|k| enabled_in(k, mode, depth)).unwrap_or(kind)
}

/// The params of the starting values a layer of `kind` gets (the layer already changes the
/// image; these are not Layer › New Adjustment Layer's identity values). Color Lookup starts on a
/// built-in film look: the reference application ships its own film-stock table, which is not
/// ours to copy.
pub fn starting_params(kind: &str) -> Option<Value> {
    Some(match kind {
        "light" => json!({"exposure": 0, "contrast": 25, "highlights": 15, "shadows": 15, "whites": 10, "blacks": -10}),
        "levels" => json!({"inBlack": 20, "gamma": 1.0, "inWhite": 220, "outBlack": 0, "outWhite": 255}),
        "curves" => json!({"points": [[0, 0], [127, 191], [255, 255]]}),
        "exposure" => json!({"exposure": 1.0, "offset": 0.0, "gamma": 1.0}),
        // Measured Vibrance +100. Saturation, Temperature, Tint and Use Legacy are left out: the
        // Vibrance kind has no temperature, tint or legacy setting yet (#8667).
        "colorVibrance" => json!({"vibrance": 100}),
        "clarityDehaze" => json!({"clarity": 50, "dehaze": 50}),
        "grain" => json!({"amount": 50, "size": 25, "roughness": 50}),
        "hueSaturation" => json!({"hue": 0, "saturation": 30, "lightness": 0, "colorize": false}),
        "colorBalance" => json!({"shadows": [0, 0, 0], "midtones": [20, -15, 15], "highlights": [0, 0, 0], "preserveLuminosity": true}),
        "blackWhite" => json!({"reds": 40, "yellows": 60, "greens": 40, "cyans": 60, "blues": 20, "magentas": 80, "tint": false}),
        // Warming Filter (85), the reference application's Lab (67.06, 32, 120) shown in sRGB.
        "photoFilter" => json!({"filter": "warming85", "density": 25, "preserveLuminosity": true}),
        "channelMixer" => json!({"red": [80, 10, 10, 5], "green": [0, 100, 0, 0], "blue": [0, 0, 100, 0], "monochrome": false}),
        "colorLookup" => json!({"lut": "fadedFilm"}),
        "selectiveColor" => json!({"method": "relative", "reds": [-20, 100, -60, 40]}),
        "invert" => json!({}),
        "posterize" => json!({"levels": 4}),
        "threshold" => json!({"level": 128}),
        "gradientMap" => json!({
            "source": {"stops": [[0, "#000000"], [1, "#ffffff"]], "midpoints": [0.5], "smoothness": 1.0, "method": "smooth"},
            "reverse": false,
            "dither": false,
        }),
        _ => return None,
    })
}

fn bad(msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: CMD.into(), msg: msg.into() }
}

/// The adjustment a new layer of `kind` starts with in a document of `mode` and `depth`.
pub fn starting_adjustment(kind: &str, mode: ColorMode, depth: SampleType) -> Result<Adjustment> {
    if kind == "light" && !Adjustment::holds_light(mode, depth) {
        // The classic layer Light makes here has its own measured values, not the Light layer's.
        return Ok(Adjustment::BrightnessContrast { brightness: 50.0, contrast: 50.0, legacy: false });
    }
    let p = starting_params(kind).ok_or_else(|| bad(format!("`{kind}` is not available yet")))?;
    crate::adjust_params::from_params(params_kind(kind), &p, None, mode)
}

/// The adjustment of the layer being made: the starting one, a Grain one with the next seed.
fn new_adjustment(kind: &str, mode: ColorMode, depth: SampleType) -> Result<Adjustment> {
    let mut adj = starting_adjustment(kind, mode, depth)?;
    crate::adjust_params::assign_grain_seed(&mut adj);
    Ok(adj)
}

/// The mask colours of the stroke: white adds the adjustment, black (Subtract) takes it away.
fn paint_colors(subtract: bool) -> ([f32; 4], [f32; 4]) {
    let (white, black) = ([1.0, 1.0, 1.0, 1.0], [0.0, 0.0, 0.0, 1.0]);
    if subtract { (black, white) } else { (white, black) }
}

/// The kind of the active layer when it is an adjustment layer the brush can paint (the dropdown follows it).
pub fn active_kind(s: &Session) -> Option<&'static str> {
    let st = s.active()?;
    let layer = st.doc.layer(st.active_layer?)?;
    match &layer.content {
        // The entry this layer's kind belongs to: "vibrance" comes back as "colorVibrance". Light and
        // Brightness/Contrast are one kind of layer in two modes.
        LayerContent::Adjustment(Adjustment::BrightnessContrast { .. }) => Some("light"),
        LayerContent::Adjustment(adj) => ENTRIES.iter().map(|e| e.kind).find(|k| params_kind(k) == adjustment_kind(adj)),
        _ => None,
    }
}

/// Does a stroke of `kind` paint into the active layer's mask: is that an adjustment layer of this kind with a mask?
pub fn paints_active(s: &Session, kind: &str) -> bool {
    active_kind(s) == Some(kind) && s.active().and_then(|st| st.doc.layer(st.active_layer?)).is_some_and(|l| l.mask.is_some())
}

/// Why a press with `kind` must not paint: it would change the mask of the active layer, and that layer is hidden
/// (#31672). The Brush's own rule for a layer mask. A press that makes a new layer has no such reason.
pub fn hidden_refusal(s: &Session, kind: &str) -> Option<&'static str> {
    if !paints_active(s, kind) {
        return None;
    }
    photocraft_engine_core::hidden_target::refusal(s, "paint.stroke", &json!({"target": "mask"}))
}

/// The adjustment a stroke asks for; without one, what the tool starts on in a document of `mode` and `depth`.
fn kind_param(p: &Value, mode: ColorMode, depth: SampleType) -> Result<&str> {
    match p.get("kind") {
        None | Some(Value::Null) => Ok(offered_kind(DEFAULT_KIND, mode, depth)),
        Some(Value::String(k)) => entry_of(k).map(|e| e.kind).ok_or_else(|| bad(format!("unknown adjustment `{k}`"))),
        Some(other) => Err(bad(format!("`kind` must be an adjustment id, not {other}"))),
    }
}

fn subtract_param(p: &Value) -> Result<bool> {
    match p.get("subtract") {
        None | Some(Value::Null) => Ok(false),
        Some(v) => v.as_bool().ok_or_else(|| bad("`subtract` must be true or false")),
    }
}

/// `"color"`: what a stroke paints into the active adjustment layer's mask, in place of Add's white and Subtract's
/// black (#31172). `None` without the key.
fn mask_color_param(p: &Value) -> Result<Option<[f32; 4]>> {
    let Some(v) = p.get("color").filter(|v| !v.is_null()) else { return Ok(None) };
    if p.get("subtract").is_some_and(|v| !v.is_null()) {
        return Err(bad("`color` and `subtract` can't be used together"));
    }
    // An object is painted full white or black, so a named colour would be dropped.
    if ["point", "rect"].iter().any(|k| p.get(*k).is_some_and(|v| !v.is_null())) {
        return Err(bad("`color` can't be used with `point` or `rect`"));
    }
    let rgb = match v {
        Value::String(hex) => crate::commands::parse_hex(hex).map(|[r, g, b, _]| [r, g, b]),
        Value::Array(a) => {
            a.iter().map(|n| n.as_f64().map(|n| n.clamp(0.0, 1.0) as f32)).collect::<Option<Vec<_>>>().and_then(|a| <[f32; 3]>::try_from(a).ok())
        }
        _ => None,
    };
    let [r, g, b] = rgb.ok_or_else(|| bad("`color` must be \"#rrggbb\" or [r, g, b]"))?;
    Ok(Some([r, g, b, 1.0]))
}

/// The `check_params` hook: an unusable `"color"` is refused before a floating selection drops.
pub(crate) fn check_params(_: &Session, id: &str, p: &Value) -> Result<()> {
    if id == CMD { mask_color_param(p).map(|_| ()) } else { Ok(()) }
}

/// The document point of `"point"`, the "Choose an object" click (#17619): `[x, y]` in document
/// pixels. `None` without the key, so a stroke is unaffected.
fn point_param(p: &Value) -> Result<Option<(f32, f32)>> {
    match p.get("point") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let two = v.as_array().filter(|a| a.len() == 2).and_then(|a| Some((a.first()?.as_f64()?, a.get(1)?.as_f64()?)));
            match two {
                Some((x, y)) if x.is_finite() && y.is_finite() => Ok(Some((x as f32, y as f32))),
                _ => Err(bad("`point` must be [x, y] in document pixels")),
            }
        }
    }
}

/// The document rectangle of `"rect"`, the "Choose an object" drag (#17620): `[x, y, w, h]` in
/// document pixels, a negative width or height (a drag up or left) normalised as Object Selection's
/// `select.object` does. `None` without the key, so a click or a stroke is unaffected.
fn rect_param(p: &Value) -> Result<Option<photocraft_geom::Rect>> {
    match p.get("rect") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let four = v.as_array().filter(|a| a.len() == 4).map(|a| a.iter().filter_map(Value::as_f64).filter(|n| n.is_finite()).collect::<Vec<_>>());
            let Some([x, y, w, h]) = four.as_deref().and_then(|v| <[f64; 4]>::try_from(v).ok()) else {
                return Err(bad("`rect` must be [x, y, w, h] in document pixels"));
            };
            let (x0, x1) = (x.min(x + w), x.max(x + w));
            let (y0, y1) = (y.min(y + h), y.max(y + h));
            let side = |n: f64| n.clamp(i32::MIN as f64, i32::MAX as f64) as i32;
            Ok(Some(photocraft_geom::Rect::new(side(x0.floor()), side(y0.floor()), side(x1.ceil()), side(y1.ceil()))))
        }
    }
}

/// The reference application's alert for a "Choose an object" rectangle with no object in it
/// (#17620), the same words Object Selection's rectangle shows. The command's result carries it
/// as `"message"`, in English like every command result, so a script is told too; the shell shows
/// its own translated copy (`adjustment_brush::no_object_alert`).
pub const NO_OBJECT_ALERT: &str = "Couldn't find an object to select. There might not be enough edge contrast, or the object might be too small.";

/// Writes `region` into `mask` the way the reference application's "Choose an object" does: only
/// 255 (Add) or only 0 (Subtract) inside the object, pixels outside it untouched. Brush Opacity and
/// Flow do not scale it (#17619). Returns the area it covered.
fn paint_object_mask(
    mask: &mut LayerMask,
    region: &photocraft_algo::selection::Region,
    subtract: bool,
    canvas: photocraft_geom::Rect,
) -> photocraft_geom::Rect {
    let area = region.bbox.intersect(&canvas);
    if area.is_empty() {
        return photocraft_geom::Rect::EMPTY;
    }
    let (w, n) = (area.width() as usize, mask.surface.channels().max(1));
    let value = if subtract { 0.0 } else { 1.0 };
    let mut data = mask.surface.read_region(area);
    for i in 0..area.height() as usize {
        for j in 0..w {
            if region.at(area.x0 + j as i32, area.y0 + i as i32) < 0.5 {
                continue;
            }
            for c in 0..n {
                data[(i * w + j) * n + c] = value;
            }
        }
    }
    mask.surface.write_region(area, &data);
    area
}

/// The search behind "Choose an object": a click's point (#17619) or a drag's rectangle (#17620).
#[derive(Clone, Copy)]
enum Pick {
    Point(f32, f32),
    Rect(photocraft_geom::Rect),
}

/// `paint.adjustmentBrush` with `"point"` or `"rect"`: the object "Choose an object"'s non-AI finder
/// finds at that point (Object Selection's, except that an object inside another is part of it, a
/// textured area is one object and a flat composite is one object covering the canvas: #20044), or
/// Object Selection's rectangle search finds inside that rectangle, on the composite (Sample All
/// Layers, whatever layer is active), applied to the mask. With an adjustment layer of
/// `kind` active its mask takes the object; otherwise a new layer of `kind` is made directly above
/// the active one. Where no object is found the reference application records one "Adjustment
/// Brush" state and changes no mask pixel (#17619, #17620); a rectangle also shows an alert.
fn run_on_object(s: &mut Session, kind: &str, subtract: bool, pick: Pick) -> Result<Value> {
    let (mode, depth) = {
        let st = s.active().ok_or(EngineError::NoDocument)?;
        (st.doc.mode, st.doc.depth)
    };
    // An adjustment layer of this kind with a mask is active: the object goes into its mask.
    let into_active = paints_active(s, kind);
    // The finder runs before the history state is opened, so the state is named for what actually
    // happened: a click or a rectangle that found no object is an "Adjustment Brush" state even with
    // a pixel layer active, as the reference application records it (#17619).
    let found = s.active().and_then(|st| {
        let layer = st.active_layer;
        match pick {
            Pick::Point(x, y) => photocraft_engine_core::smartselect_cmds::find_choose_object(&st.doc, x, y),
            Pick::Rect(r) => photocraft_engine_core::smartselect_cmds::find_object_in_rect(&st.doc, layer, true, r),
        }
    });
    let label = if found.is_some() && !into_active { NEW_LAYER_LABEL } else { STROKE_LABEL };
    let (id, damage) = s.edit(label, |doc, active| {
        let Some(region) = found.as_ref() else {
            return Ok((None, photocraft_geom::Rect::EMPTY));
        };
        let covered = region.bbox.intersect(&doc.bounds());
        if into_active {
            let id = (*active).ok_or(EngineError::NoDocument)?;
            let canvas = doc.bounds();
            let mask = doc.layer_mut(id).and_then(|l| l.mask.as_mut()).ok_or_else(|| bad("the active layer has no mask to add the object to"))?;
            paint_object_mask(mask, region, subtract, canvas);
            return Ok((Some(id), covered));
        }
        // A live selection is left where it is: the issue measured the object's mask, not a merge
        // with a selection, and consuming it here would change what the user sees for nothing.
        let mut mask = mask_at_depth(LayerMask::hide_all(), depth)?;
        paint_object_mask(&mut mask, region, subtract, doc.bounds());
        let entry = entry_of(kind).map_or(kind, |e| e.label);
        // Made after the mask steps, so their failure takes no Grain seed. An edit refused as it is applied leaves a gap.
        let mut l = Layer::new(doc.next_layer_name(entry), LayerContent::Adjustment(new_adjustment(kind, mode, depth)?));
        l.mask = Some(mask);
        // Directly above the active layer: with the Background active, above it and below the layer
        // over it, as the reference application puts it (#17619).
        let id = doc.insert_above(*active, l);
        *active = Some(id);
        Ok((Some(id), covered))
    })?;
    let Some(id) = id else {
        return Ok(match pick {
            Pick::Rect(_) => json!({"object": false, "created": false, "message": NO_OBJECT_ALERT}),
            Pick::Point(..) => json!({"object": false, "created": false}),
        });
    };
    s.hint_damage(damage);
    // The new layer's mask is the target, and the colours are the stroke's.
    crate::commands::channel_cmds::target_layer_mask(s);
    let (fg, bg) = paint_colors(subtract);
    s.tools.foreground = fg;
    s.tools.background = bg;
    Ok(json!({"layer": id.0, "created": !into_active, "object": true, "damage": [damage.x0, damage.y0, damage.width(), damage.height()]}))
}

/// The mask a new layer starts with, and where it reveals the adjustment: the selection, which goes away, else all
/// black.
fn take_starting_mask(doc: &mut Document) -> Result<(LayerMask, photocraft_geom::Rect)> {
    Ok(match selection_mask(doc)? {
        Some(mask) => (mask, doc.selection.take().map_or(photocraft_geom::Rect::EMPTY, |sel| sel.content_bounds())),
        None => (mask_at_depth(LayerMask::hide_all(), doc.depth)?, photocraft_geom::Rect::EMPTY),
    })
}

/// `paint.adjustmentBrush.addLayer`: a layer of the entry's kind above the active one, also when that one is of the
/// same kind, with its mask targeted. The colours stay, so a tool set to Subtract keeps subtracting.
fn run_add_layer(s: &mut Session, p: &Value) -> Result<Value> {
    let (kind, entry) = add_layer_refusal(s, p)?;
    let (mode, depth) = {
        let st = s.active().ok_or(EngineError::NoDocument)?;
        (st.doc.mode, st.doc.depth)
    };
    let label = format!("New {} Layer", starting_adjustment(kind, mode, depth)?.layer_label());
    let (id, revealed) = s.edit(&label, |doc, active| {
        let (mask, revealed) = take_starting_mask(doc)?;
        let mut l = Layer::new(doc.next_layer_name(entry.label), LayerContent::Adjustment(new_adjustment(kind, mode, depth)?));
        l.mask = Some(mask);
        let id = crate::layer_place::insert_new(doc, *active, l, crate::layer_place::Place::Auto);
        *active = Some(id);
        Ok((id, revealed.intersect(&doc.bounds())))
    })?;
    s.hint_damage(revealed);
    // Targeting the mask swaps in the mask's own pair, so the tool's colours (Subtract's black and white) are put back.
    let (fg, bg) = (s.tools.foreground, s.tools.background);
    crate::commands::channel_cmds::target_layer_mask(s);
    s.tools.foreground = fg;
    s.tools.background = bg;
    Ok(json!({"layer": id.0}))
}

/// Why `paint.adjustmentBrush.addLayer` with `p` can't make its layer, else the entry's kind and the entry. Also run
/// before a floating selection is dropped (`Session::admit`), so a refusal leaves the piece floating.
fn add_layer_refusal<'a>(s: &Session, p: &'a Value) -> Result<(&'a str, &'static Entry)> {
    let bad = |msg: String| EngineError::BadParams { cmd: ADD_LAYER.into(), msg };
    let (mode, depth) = {
        let st = s.active().ok_or(EngineError::NoDocument)?;
        (st.doc.mode, st.doc.depth)
    };
    if mode == ColorMode::Indexed {
        return Err(EngineError::Other(INDEXED_ALERT.into()));
    }
    let kind = p.get("kind").and_then(Value::as_str).ok_or_else(|| bad("`kind` must be an adjustment id".into()))?;
    let entry = entry_of(kind).ok_or_else(|| bad(format!("unknown adjustment `{kind}`")))?;
    if not_available_yet(kind, mode, depth) {
        return Err(bad(format!("`{kind}` is not available yet")));
    }
    if !enabled_in(kind, mode, depth) {
        return Err(bad(format!("`{kind}` is not available in this document's color mode or bit depth")));
    }
    starting_adjustment(kind, mode, depth)?;
    Ok((kind, entry))
}

/// The refusals of `paint.adjustmentBrush.addLayer` for `Session::admit`, run before a floating selection drops.
pub(crate) fn add_layer_admit(s: &Session, id: &str, p: &Value) -> Result<()> {
    if id != ADD_LAYER {
        return Ok(());
    }
    add_layer_refusal(s, p).map(|_| ())
}

/// `paint.adjustmentBrush`.
fn run(s: &mut Session, p: &Value) -> Result<Value> {
    if !p.is_object() {
        return Err(bad("params must be an object"));
    }
    let (mode, depth) = {
        let st = s.active().ok_or(EngineError::NoDocument)?;
        (st.doc.mode, st.doc.depth)
    };
    if mode == ColorMode::Indexed {
        return Err(EngineError::Other(INDEXED_ALERT.into()));
    }
    let kind = kind_param(p, mode, depth)?;
    if let Some(why) = hidden_refusal(s, kind) {
        return Err(EngineError::Other(why.into()));
    }
    let offered = offered_now(s, kind);
    if !offered && not_available_yet(kind, mode, depth) {
        return Err(bad(format!("`{kind}` is not available yet")));
    }
    if !offered {
        return Err(bad(format!("`{kind}` is not available in this document's color mode or bit depth")));
    }
    // Subtract acts on an existing layer's mask only: in a new layer's black mask it would show nothing.
    let into_active = paints_active(s, kind);
    let subtract = subtract_param(p)? && into_active;
    let mask_color = mask_color_param(p)?;
    // `"point"` / `"rect"`: the "Choose an object" click (#17619) and drag (#17620), the same
    // behaviour without the UI.
    match (point_param(p)?, rect_param(p)?) {
        (Some(_), Some(_)) => return Err(bad("`point` and `rect` can't be used together")),
        (Some((x, y)), None) => return run_on_object(s, kind, subtract, Pick::Point(x, y)),
        (None, Some(r)) => return run_on_object(s, kind, subtract, Pick::Rect(r)),
        (None, None) => {}
    }
    // A new layer's mask is always painted white; only an existing one takes `color`.
    let mask_color = mask_color.filter(|_| into_active);
    let (fg, bg) = paint_colors(subtract);
    let paint = mask_color.unwrap_or(fg);
    // The stroke params without the tool's own keys, painting the mask in its colour.
    let mut q = p.clone();
    if let Some(o) = q.as_object_mut() {
        o.remove("kind");
        o.remove("subtract");
        o.remove("erase");
        o.remove("mode");
        o.remove("fill");
        o.insert("color".into(), json!([paint[0], paint[1], paint[2]]));
        o.insert("target".into(), json!("mask"));
    }
    let pts = super::brush_cmds::parse_points(&q, CMD)?;
    let mut brush = super::brush_cmds::resolve_brush(s, &q, CMD)?;
    brush.color = paint;
    brush.color_cmyk = None;
    brush.erase = false;
    brush.mode = photocraft_color::BlendMode::Normal;
    brush.behind = false;
    if mask_color.is_some() {
        // The grey the Brush writes for this colour on the same mask.
        brush = super::brush_cmds::mask_gray_in_doc(s, &q, brush);
    }
    let zoom = q.get("zoom").and_then(Value::as_f64).filter(|z| z.is_finite() && *z > 0.0).unwrap_or(1.0) as f32;
    // A layer of this kind without a mask takes no stroke: a second one above it would apply the adjustment twice.
    if active_kind(s) == Some(kind) && !paints_active(s, kind) {
        return Err(EngineError::Other(NO_MASK_ERROR.into()));
    }

    // An adjustment layer of this kind with a mask is active: paint into its mask.
    let result = if into_active {
        let mut r = super::brush_cmds::stroke_into(s, CMD, &q, STROKE_LABEL, brush, pts)?;
        r["created"] = json!(false);
        r
    } else {
        let label = entry_of(kind).map_or(kind, |e| e.label);
        let (id, damage) = s.edit(NEW_LAYER_LABEL, |doc, active| {
            // The stroke adds to the selection's mask unclipped.
            let (mut mask, revealed) = take_starting_mask(doc)?;
            let clip = doc.bounds().union(&mask.surface.tile_bounds());
            let painted = photocraft_paint::render_stroke_clipped(&mut mask.surface, &brush, &pts, None, false, zoom, Some(clip));
            // Made after the mask steps, so their failure takes no Grain seed. An edit refused as it is applied leaves a gap.
            let mut l = Layer::new(doc.next_layer_name(label), LayerContent::Adjustment(new_adjustment(kind, mode, depth)?));
            l.mask = Some(mask);
            let id = crate::layer_place::insert_new(doc, *active, l, crate::layer_place::Place::Auto);
            *active = Some(id);
            // The image changes where the mask reveals the adjustment: the selection and the stroke.
            Ok((id, painted.union(&revealed).intersect(&doc.bounds())))
        })?;
        s.hint_damage(damage);
        json!({"layer": id.0, "created": true, "damage": [damage.x0, damage.y0, damage.width(), damage.height()]})
    };
    // The painted mask is the target. The colours are Add's or Subtract's, unless the stroke named its own.
    crate::commands::channel_cmds::target_layer_mask(s);
    if mask_color.is_none() {
        s.tools.foreground = fg;
        s.tools.background = bg;
    }
    Ok(result)
}

/// Enabled with a document open.
fn enabled(s: &Session) -> std::result::Result<(), String> {
    if s.active().is_none() {
        return Err("no document".into());
    }
    Ok(())
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: CMD,
            label: "Adjustment Brush",
            menu: &[],
            shortcut: None,
            params: r##"{"kind":"light|levels|colorVibrance|clarityDehaze|grain|curves|exposure|hueSaturation|colorBalance|blackWhite|photoFilter|channelMixer|colorLookup|selectiveColor|invert|posterize|threshold|gradientMap"="light","subtract":bool=false (paint black: remove the adjustment),"color":"#rrggbb"|[r,g,b]? (instead of "subtract", and not with "point" or "rect": the colour a stroke paints into the active adjustment layer's mask, as its grey; such a stroke changes no foreground or background colour, though it targets the mask, which shows the mask's own pair; a new layer's stroke is white whatever it says, and sets the mask's pair as Add does),"points":[[x,y,pressure?],…],"point":[x,y] (the object the finder shows here, on the composite, an object inside another as part of it, a textured area as one object, a flat composite as the whole canvas: 255 inside it in the mask, 0 with subtract, hard-edged; no layer is made and only one state is recorded where no object is found),"rect":[x,y,w,h] (the same for the object Object Selection's rectangle search finds inside it; where none is found the result also carries the alert as "message"; "point" or "rect" takes the place of "points"),"size":px=tool size,"hardness":0..1,"opacity":0..1,"flow":0..1,"smoothing":0..1,"seed":u64?,"zoom":number=1} → {"layer"?,"created":bool,"object":bool?,"message"?,"damage"?} (with an adjustment layer of this kind active, the stroke or the object paints its mask; else it makes the layer above the active one, its mask black or the selection, and paints the stroke white; "light" makes a Light layer in 8 and 16 bit RGB and a Brightness/Contrast layer in 32 bit RGB, Grayscale, CMYK and Lab, and paints into an active layer of either kind; "clarityDehaze" and "grain" work in 8 and 16 bit RGB only)"##,
            enabled,
            run,
            journal: true,
        },
        CommandSpec {
            id: ADD_LAYER,
            label: "Add new adjustment",
            menu: &[],
            shortcut: None,
            params: r#"{"kind":"light|levels|colorVibrance|clarityDehaze|grain|curves|exposure|hueSaturation|colorBalance|blackWhite|photoFilter|channelMixer|colorLookup|selectiveColor|invert|posterize|threshold|gradientMap"} → {"layer"} (a new layer with the Adjustment Brush's starting values above the active one, its mask the selection, else black, and targeted for the next stroke; the kinds a document takes are paint.adjustmentBrush's)"#,
            enabled,
            run: run_add_layer,
            journal: true,
        },
    ]
}
