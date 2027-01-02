//! Live gradients: the Gradient tool's non-destructive mode (Photoshop 2023+). A drag makes a
//! Gradient Fill layer above the active layer, masked by the selection, whose start and end
//! points, colour stops, opacity stops and midpoints stay editable on canvas afterwards. The
//! classic destructive mode is `paint.gradient`.
//!
//! A live gradient is laid out on the canvas ("Align with layer" off), so its handles stay put
//! when its mask changes. Its start/end points are stored as the fill's angle, scale and centre
//! offset (`photocraft_compose::gradient_fill`), which is what a PSD Gradient Fill holds, and it
//! renders the same pixels as painting the same drag with `paint.gradient`.
//!
//! Every edit is one command, so one history step per gesture: the UI previews a drag with
//! [`apply_set`] and commits it once on release.

use crate::presets::PresetsExt;
use photocraft_color::Color;
use photocraft_compose::gradient_fill as gf;
use photocraft_doc::effects::GradientInterpolation;
use photocraft_doc::{ColorMode, Document, Fill, GradientStyle, Layer, LayerContent, LayerId};
use photocraft_geom::Rect;
use photocraft_io::gradient_bake;
use serde_json::{Value, json};

use crate::commands::{CommandSpec, check_pixels_unlocked, layer_param, parse_blend};
use crate::layer_place::{Place, insert_new};
use crate::presets::gradients::{GradientPreset, transparency_param_preserving};
use crate::{DocState, EngineError, Result, Session};

mod doc_tones;
mod source;
pub use doc_tones::DocTones;
pub use source::{fill_in_mode, rebake, source_view};

pub const CREATE: &str = "gradient.fill.create";
pub const SET: &str = "gradient.fill.set";
pub const STOP: &str = "gradient.fill.stop";
pub const GET: &str = "gradient.fill.get";
/// A Gradient tool drag cannot create a fill from a selection with Lock All.
pub const LOCK_ALL_REFUSAL: &str = "Could not use the gradient tool because the layer is locked.";

/// The refusal shared by Gradient tool releases and direct Gradient Fill creation.
pub fn create_mode_refusal(mode: ColorMode) -> Option<&'static str> {
    match mode {
        ColorMode::Indexed => {
            Some("Could not use the gradient tool because it does not work with Indexed Color images (convert image to RGB Color mode to edit).")
        }
        ColorMode::Bitmap => Some("Could not use the gradient tool because it does not work with Bitmap images (convert image to Grayscale mode to edit)."),
        ColorMode::Multichannel => {
            Some("Could not use the gradient tool because it does not work with Multichannel images (convert image to RGB Color mode to edit).")
        }
        _ => None,
    }
}

/// Largest coordinate accepted for a start/end point (pixels).
const MAX_COORD: f32 = 1.0e7;

/// Scale range of a Gradient Fill layer (a fraction): Photoshop allows 1–1000 %.
/// Gradient Overlay effects have a separate range; the live tool creates fill layers.
pub const SCALE_RANGE: (f32, f32) = (0.01, 10.0);

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

/// The `angle` param (degrees) normalised to (-180, 180], or `default` when absent. Rejects
/// a non-number or one beyond f32 range: an infinite angle renders NaN and can't be saved.
pub(crate) fn angle_param(cmd: &str, p: &Value, default: f32) -> Result<f32> {
    let Some(a) = p.get("angle") else { return Ok(default) };
    let a = a.as_f64().map(|v| v as f32).filter(|v| v.is_finite()).ok_or_else(|| bad(cmd, "`angle` is a number (degrees)"))?.rem_euclid(360.0);
    Ok(if a > 180.0 { a - 360.0 } else { a })
}

/// The params a recording keeps for `layer.newFillLayer.gradient`: the colours it made the layer
/// with, as the reference application records them (#24779). A step without `from` or `to`
/// keeps the toolbox colours it used, and the Foreground to Transparent default becomes two stops
/// of that colour fading out, so it plays the same fill whatever the toolbox colours are then and
/// saves as an `.atn` step. A layer that got the Smooth method by default records it, as a step without
/// a method plays its plain stops ([`played_new_layer`], #27124); its `foreground` and `background`
/// stops become the colours they were, as the method was chosen for those. Each colour is the one the command used, at its precision: a given
/// hex string as given, else `#rrggbb` when that is exact and opaque, else `[r, g, b, a]` (the
/// `.atn` writer rounds that to 8 bits, and refuses one with alpha).
pub(crate) fn recorded_new_layer(s: &Session, p: Value) -> Value {
    const ID: &str = "layer.newFillLayer.gradient";
    let mut o = match p {
        Value::Null => serde_json::Map::new(),
        Value::Object(o) => o,
        p => return p,
    };
    // Runs after the command: the new layer is the active one.
    let made = s.active().and_then(|d| d.doc.layer(d.active_layer?)).map(|l| &l.content);
    let smooth = gradient_bake::Method::Smooth.name();
    let got_smooth = names_no_method(&o) && matches!(made, Some(LayerContent::Fill(Fill::Gradient { interpolation: Some(i), .. })) if i.method == smooth);
    if got_smooth {
        o.insert("method".into(), smooth.into());
    }
    if o.get("stops").is_some_and(|v| !v.is_null()) {
        // The method was chosen for the toolbox colours of now: a recorded `foreground` or `background` stop would
        // play with the colours of then, and Smooth would be a given method that is never checked against them.
        if got_smooth && let Some(stops) = o.get_mut("stops").and_then(Value::as_array_mut) {
            for stop in stops {
                if let Some(c) = stop.as_array_mut().and_then(|s| s.get_mut(1)) {
                    let used = match c.as_str() {
                        Some("foreground") => s.tools.foreground,
                        Some("background") => s.tools.background,
                        _ => continue,
                    };
                    *c = used_colour(used);
                }
            }
        }
        return Value::Object(o);
    }
    // The command reads a null as absent; the `.atn` writer would refuse it.
    o.retain(|k, v| !(v.is_null() && matches!(k.as_str(), "from" | "to" | "stops" | "transparency")));
    let given = Value::Object(o.clone());
    let colour = |key: &str, toolbox: [f32; 4]| -> Option<Value> {
        if let Some(v @ Value::String(h)) = given.get(key)
            && crate::cmd::parse_hex(h).is_some()
        {
            return Some(v.clone());
        }
        let c = crate::cmd::color_param(ID, &given, key, toolbox).ok()?;
        Some(used_colour(c))
    };
    let (Some(from), Some(to)) = (colour("from", s.tools.foreground), colour("to", s.tools.background)) else { return given };
    // Stops clamp their colours to 0..1 where the endpoints don't, so a `from` outside that range
    // keeps the endpoint form, with itself at both ends and the same fade.
    let in_range = from.as_array().is_none_or(|c| c.iter().all(|v| v.as_f64().is_some_and(|v| (0.0..=1.0).contains(&v))));
    if !o.contains_key("to") && !o.contains_key("transparency") && !in_range {
        o.insert("from".into(), from.clone());
        o.insert("to".into(), from);
        o.insert("transparency".into(), json!([[0, 100], [1, 0]]));
    } else if !o.contains_key("to") && !o.contains_key("transparency") {
        o.remove("from");
        o.insert("stops".into(), json!([[0, from.clone()], [1, from]]));
        o.insert("transparency".into(), json!([[0, 100], [1, 0]]));
    } else {
        o.insert("from".into(), from);
        o.insert("to".into(), to);
    }
    Value::Object(o)
}

/// A colour a recording keeps: `#rrggbb` when that is exact and opaque, else `[r, g, b, a]`.
fn used_colour(c: [f32; 4]) -> Value {
    let byte = |v: f32| (0.0..=1.0).contains(&v) && (v * 255.0).round() / 255.0 == v;
    if c[3] == 1.0 && c[..3].iter().all(|v| byte(*v)) { json!(crate::adjust_params::hex([c[0], c[1], c[2]])) } else { json!(c) }
}

/// Whether the params of `layer.newFillLayer.gradient` leave its method to the default.
fn names_no_method(p: &serde_json::Map<String, Value>) -> bool {
    ["method", "smoothness"].iter().all(|k| p.get(*k).is_none_or(Value::is_null))
}

/// A stored `layer.newFillLayer.gradient` step without a method plays its plain stops, as it did before the command's
/// default became Smooth (#27124).
pub(crate) fn played_new_layer(p: &mut Value) {
    if p.is_null() {
        *p = json!({});
    }
    if let Some(o) = p.as_object_mut().filter(|o| names_no_method(o)) {
        o.insert("method".into(), gradient_bake::Method::Classic.name().into());
    }
}

fn num(p: &Value, k: &str) -> Option<f32> {
    p.get(k).and_then(Value::as_f64).map(|v| v as f32).filter(|v| v.is_finite())
}

fn point(cmd: &str, p: &Value, k: &str) -> Result<Option<[f32; 2]>> {
    let Some(v) = p.get(k) else { return Ok(None) };
    let a = v.as_array().filter(|a| a.len() == 2).ok_or_else(|| bad(cmd, format!("`{k}` is [x, y]")))?;
    let c = |i: usize| a.get(i).and_then(Value::as_f64).map(|v| v as f32).filter(|v| v.is_finite() && v.abs() <= MAX_COORD);
    match (c(0), c(1)) {
        (Some(x), Some(y)) => Ok(Some([x, y])),
        _ => Err(bad(cmd, format!("`{k}` needs finite coordinates within ±{MAX_COORD}"))),
    }
}

/// The centre of the pixel `p` falls in.
fn pixel_centre(p: [f32; 2]) -> [f32; 2] {
    [p[0].floor() + 0.5, p[1].floor() + 0.5]
}

fn style_param(cmd: &str, p: &Value) -> Result<Option<GradientStyle>> {
    match p.get("style") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => match s.to_ascii_lowercase().as_str() {
            "linear" => Ok(Some(GradientStyle::Linear)),
            "radial" => Ok(Some(GradientStyle::Radial)),
            "angle" => Ok(Some(GradientStyle::Angle)),
            "reflected" => Ok(Some(GradientStyle::Reflected)),
            "diamond" => Ok(Some(GradientStyle::Diamond)),
            o => Err(bad(cmd, format!("unknown style `{o}` (linear|radial|angle|reflected|diamond)"))),
        },
        Some(_) => Err(bad(cmd, "`style` is a string")),
    }
}

pub fn style_name(s: GradientStyle) -> &'static str {
    match s {
        // Shape Burst belongs to strokes; a fill (a PSD can carry it) is laid out and reported as Linear.
        GradientStyle::Linear | GradientStyle::ShapeBurst => "linear",
        GradientStyle::Radial => "radial",
        GradientStyle::Angle => "angle",
        GradientStyle::Reflected => "reflected",
        GradientStyle::Diamond => "diamond",
    }
}

/// A stop colour: `"#rrggbb"`, `"#rrggbbaa"`, `[r, g, b, a?]` (0..1), `"foreground"` or
/// `"background"`.
fn parse_color(v: &Value, fg: [f32; 4], bg: [f32; 4]) -> Option<Color> {
    let c = match v {
        Value::String(s) if s == "foreground" => fg,
        Value::String(s) if s == "background" => bg,
        Value::String(s) => {
            let h = s.trim_start_matches('#');
            let b = |i: usize| h.get(i..i + 2).and_then(|x| u8::from_str_radix(x, 16).ok()).map(|v| f32::from(v) / 255.0);
            match h.len() {
                6 => [b(0)?, b(2)?, b(4)?, 1.0],
                8 => [b(0)?, b(2)?, b(4)?, b(6)?],
                _ => return None,
            }
        }
        Value::Array(a) if (3..=4).contains(&a.len()) => {
            let f = |i: usize| a.get(i).and_then(Value::as_f64).map(|v| v as f32).filter(|v| v.is_finite());
            [f(0)?, f(1)?, f(2)?, if a.len() == 4 { f(3)? } else { 1.0 }]
        }
        _ => return None,
    };
    let c = c.map(|v| v.clamp(0.0, 1.0));
    Some(Color::rgba(c[0], c[1], c[2], c[3]))
}

fn hex(c: &Color) -> String {
    let rgb = c.to_rgb();
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    if c.alpha >= 1.0 {
        format!("#{:02x}{:02x}{:02x}", q(rgb[0]), q(rgb[1]), q(rgb[2]))
    } else {
        format!("#{:02x}{:02x}{:02x}{:02x}", q(rgb[0]), q(rgb[1]), q(rgb[2]), q(c.alpha))
    }
}

/// The gradient a `gradient.fill.create` uses: a preset (`"gradient"`), explicit `"stops"`,
/// else the current gradient (Gradients panel); explicit `"transparency"` stops replace its own.
fn preset_param(s: &Session, p: &Value, cmd: &str) -> Result<GradientPreset> {
    if let Some(name) = p.get("gradient").and_then(Value::as_str) {
        let groups = &s.presets().gradients;
        return groups
            .iter()
            .flat_map(|g| g.items.iter())
            .find(|g| g.name.eq_ignore_ascii_case(name))
            .cloned()
            .ok_or_else(|| bad(cmd, format!("no gradient preset \"{name}\" (see gradient.presets.list)")))?
            .with_transparency(p, cmd);
    }
    if p.get("stops").is_some() {
        return GradientPreset::from_params("Custom", p, cmd);
    }
    s.presets().gradient.clone().with_transparency(p, cmd)
}

/// The fill and frame of gradient fill layer `id`.
fn gradient_of(s: &Session, id: LayerId, cmd: &str) -> Result<(Fill, Rect)> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let l = d.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    match &l.content {
        LayerContent::Fill(f @ Fill::Gradient { .. }) => Ok((f.clone(), photocraft_compose::fill_frame(l, d.doc.bounds()))),
        _ => Err(bad(cmd, format!("layer \"{}\" is not a gradient fill layer", l.name))),
    }
}

/// Whether the active layer is a gradient fill layer (the commands' `enabled`).
pub fn has_gradient_fill(s: &Session) -> std::result::Result<(), String> {
    let l = crate::active_layer_of(s)?;
    if matches!(l.content, LayerContent::Fill(Fill::Gradient { .. })) { Ok(()) } else { Err("the active layer is not a gradient fill layer".into()) }
}

fn has_doc(s: &Session) -> std::result::Result<(), String> {
    s.active().map(|_| ()).ok_or_else(|| "no document open".into())
}

pub(crate) fn clamp_scale(v: f32) -> f32 {
    v.clamp(SCALE_RANGE.0, SCALE_RANGE.1)
}

/// The frame a gradient fill of `layer` (with `align`) is laid out in.
fn frame_with_align(layer: &Layer, f: &Fill, canvas: Rect) -> Rect {
    let mut l = layer.clone();
    l.content = LayerContent::Fill(f.clone());
    photocraft_compose::fill_frame(&l, canvas)
}

/// Applies `gradient.fill.set` params to a gradient fill (`layer` gives its frame; `fg`/`bg`
/// resolve stop colours). Pure, so the canvas previews a handle drag with exactly what the
/// command will commit.
///
/// A fill that keeps Photoshop's own gradient (#13557) is edited through it: `stops`,
/// `midpoints` and `transparency` are its stops, `method` and `smoothness` its interpolation,
/// and the result is baked again ([`source_view`]).
pub fn apply_set(layer: &Layer, f: &Fill, canvas: Rect, p: &Value, fg: [f32; 4], bg: [f32; 4]) -> Result<Fill> {
    const CMD: &str = SET;
    let view = source_view(f);
    let mut out = view.clone();
    source::apply_interpolation_params(CMD, &mut out, p)?;
    let Fill::Gradient { aspect_ratio, stops, angle, scale, style, reverse, opacity_stops, midpoints, offset, dither, align, interpolation: _ } = &mut out
    else {
        return Err(bad(CMD, "not a gradient fill"));
    };
    let old_frame = frame_with_align(layer, f, canvas);
    let old_handles = gf::handles(*style, *angle, *scale, *offset, old_frame);
    if let Some(value) = aspect_ratio_param(CMD, p)? {
        *aspect_ratio = value;
    }
    if let Some(v) = p.get("align") {
        *align = v.as_bool().ok_or_else(|| bad(CMD, "`align` is a boolean"))?;
    }
    let new_style = style_param(CMD, p)?;
    let explicit_geometry = ["angle", "scale", "offset"].iter().any(|k| p.get(*k).is_some());
    *angle = angle_param(CMD, p, *angle)?;
    if p.get("scale").is_some() {
        let v = num(p, "scale").filter(|v| *v > 0.0).ok_or_else(|| bad(CMD, "`scale` is a positive percentage"))?;
        *scale = clamp_scale(v / 100.0);
    }
    if let Some(o) = p.get("offset") {
        let a = o.as_array().filter(|a| a.len() == 2).ok_or_else(|| bad(CMD, "`offset` is [x%, y%]"))?;
        let c = |i: usize| a.get(i).and_then(Value::as_f64).map(|v| v as f32).filter(|v| v.is_finite() && v.abs() <= 1.0e5);
        let (Some(x), Some(y)) = (c(0), c(1)) else { return Err(bad(CMD, "`offset` needs finite percentages")) };
        *offset = (x / 100.0, y / 100.0);
    }
    if let Some(v) = p.get("reverse") {
        *reverse = v.as_bool().ok_or_else(|| bad(CMD, "`reverse` is a boolean"))?;
    }
    if let Some(v) = p.get("dither") {
        *dither = v.as_bool().ok_or_else(|| bad(CMD, "`dither` is a boolean"))?;
    }
    let from = point(CMD, p, "from")?;
    let to = point(CMD, p, "to")?;
    let frame = {
        let tmp = Fill::Gradient {
            aspect_ratio: 1.0,
            stops: Vec::new(),
            angle: *angle,
            scale: *scale,
            style: *style,
            reverse: *reverse,
            opacity_stops: Vec::new(),
            midpoints: Vec::new(),
            offset: *offset,
            dither: *dither,
            align: *align,
            interpolation: None,
        };
        frame_with_align(layer, &tmp, canvas)
    };
    // A style change alone keeps the handles where they are (they are what the user placed).
    let style_changed = new_style.is_some_and(|ns| ns != *style);
    if let Some(ns) = new_style {
        *style = ns;
    }
    if from.is_some() || to.is_some() || (style_changed && !explicit_geometry) {
        let cur = if from.is_some() || to.is_some() { gf::handles(*style, *angle, *scale, *offset, frame) } else { old_handles };
        let (f0, t0) = (from.unwrap_or(cur.0), to.unwrap_or(cur.1));
        let (a, s, o) = gf::from_handles(*style, f0, t0, frame, *angle);
        (*angle, *scale, *offset) = (a, clamp_scale(s), o);
        // Past the scale range the dragged handle stops; the other one stays where it is (#1243).
        // (Linear centres on the midpoint, so a clamped scale would otherwise move both ends.)
        let anchor = match (from, to) {
            (Some(_), None) => Some((t0, false)),
            (None, Some(_)) => Some((f0, true)),
            _ => None,
        };
        if let Some((pin, is_start)) = anchor
            && *scale != s
        {
            let (f1, t1) = gf::handles(*style, *angle, *scale, *offset, frame);
            let at = if is_start { f1 } else { t1 };
            let (dx, dy) = (pin[0] - at[0], pin[1] - at[1]);
            let (w, h) = (frame.width().max(1) as f32, frame.height().max(1) as f32);
            *offset = (offset.0 + dx / w, offset.1 + dy / h);
        }
    }
    if let Some(v) = p.get("stops") {
        let arr = v.as_array().ok_or_else(|| bad(CMD, "`stops` is [[location, colour], …]"))?;
        let mut new = Vec::with_capacity(arr.len());
        for s in arr {
            let pair = s.as_array().filter(|a| a.len() == 2).ok_or_else(|| bad(CMD, "a stop is [location 0..1, colour]"))?;
            let t = pair.first().and_then(Value::as_f64).map(|v| v as f32).filter(|v| v.is_finite()).ok_or_else(|| bad(CMD, "stop location is a number"))?;
            let c = pair
                .get(1)
                .and_then(|c| parse_color(c, fg, bg))
                .ok_or_else(|| bad(CMD, "stop colour is \"#rrggbb\", [r,g,b,a], \"foreground\" or \"background\""))?;
            new.push((t.clamp(0.0, 1.0), c));
        }
        if new.len() < 2 {
            return Err(bad(CMD, "a gradient needs at least 2 colour stops"));
        }
        if new.len() > 1024 {
            return Err(bad(CMD, "too many colour stops (max 1024)"));
        }
        new.sort_by(|a, b| a.0.total_cmp(&b.0));
        if new.len() != stops.len() {
            midpoints.clear();
        }
        *stops = new;
    }
    if let Some(new) = transparency_param_preserving(p, CMD, opacity_stops)? {
        *opacity_stops = new;
    }
    if let Some(v) = p.get("midpoints") {
        let arr = v.as_array().ok_or_else(|| bad(CMD, "`midpoints` is [0..1, …] (one per segment)"))?;
        let mids: Option<Vec<f32>> = arr.iter().map(|m| m.as_f64().map(|v| v as f32).filter(|v| v.is_finite()).map(|v| v.clamp(0.05, 0.95))).collect();
        let mids = mids.ok_or_else(|| bad(CMD, "midpoints are numbers"))?;
        if mids.len() > stops.len().saturating_sub(1) {
            return Err(bad(CMD, format!("{} midpoints for {} segments", mids.len(), stops.len().saturating_sub(1))));
        }
        *midpoints = mids;
    }
    Ok(source::rebake_layer(out, &view, f))
}

fn aspect_ratio_param(cmd: &str, p: &Value) -> Result<Option<f32>> {
    p.get("aspectRatio")
        .map(|value| {
            value
                .as_f64()
                .filter(|v| v.is_finite() && (1.0..=20.0).contains(v))
                .map(|v| v as f32)
                .ok_or_else(|| bad(cmd, "`aspectRatio` is a finite number from 1 to 20"))
        })
        .transpose()
}

/// The Gradient Fill layer `gradient.fill.create` adds to `doc` for `p` (also the canvas's live
/// preview of a Gradient tool drag): laid out on the canvas, so the handles land exactly where
/// the drag was. The selection becomes its mask (`create` then drops it, #12196); without a
/// selection it uses the same default-mask preference as a new fill layer from the Layer menu.
pub fn new_layer(s: &Session, doc: &Document, p: &Value) -> Result<Layer> {
    const CMD: &str = CREATE;
    let from = point(CMD, p, "from")?.ok_or_else(|| bad(CMD, "missing `from` [x, y]"))?;
    let to = point(CMD, p, "to")?.ok_or_else(|| bad(CMD, "missing `to` [x, y]"))?;
    let style = style_param(CMD, p)?.unwrap_or_default();
    // An Angle drag's points snap to the centre of the pixel they fall in, as the painted
    // gradient's do (#13061), so the live fill's seam lies on the same row as the classic one.
    let (from, to) = if style == GradientStyle::Angle { (pixel_centre(from), pixel_centre(to)) } else { (from, to) };
    let g = preset_param(s, p, CMD)?;
    let (stops, opacity_stops) = g.fill_stops(s.tools.foreground, s.tools.background);
    let stops = DocTones::of(s).stops(stops);
    let reverse = p.get("reverse").and_then(Value::as_bool).unwrap_or(false);
    let dither = p.get("dither").and_then(Value::as_bool).unwrap_or(true);
    let opacity = num(p, "opacity").unwrap_or(100.0).clamp(0.0, 100.0) / 100.0;
    let blend = match p.get("mode").and_then(Value::as_str) {
        None | Some("") => photocraft_color::BlendMode::Normal,
        Some(m) => parse_blend(m).ok_or_else(|| bad(CMD, format!("unknown blend mode `{m}`")))?,
    };
    let canvas = doc.bounds();
    if canvas.is_empty() {
        return Err(bad(CMD, "the document is empty"));
    }
    let (angle, scale, offset) = gf::from_handles(style, from, to, canvas, 0.0);
    let fill = Fill::Gradient {
        aspect_ratio: aspect_ratio_param(CMD, p)?.unwrap_or(1.0),
        stops,
        angle,
        scale: clamp_scale(scale),
        style,
        reverse,
        opacity_stops,
        midpoints: Vec::new(),
        offset,
        dither,
        align: false,
        interpolation: None,
    };
    // Baked from the colours as given (in Grayscale from their tones), then converted once for the document (`fill_in_mode`).
    let fill = match source::method_param(CMD, p)? {
        Some(method) => with_method(fill, method),
        None => with_default_method(fill),
    };
    let fill = fill_in_mode(fill, None, doc);
    let mut l = Layer::new(doc.next_numbered_layer_name("Gradient Fill"), LayerContent::Fill(fill));
    l.opacity = opacity;
    l.blend = blend;
    l.mask = crate::commands::selection_mask(doc)?;
    if l.mask.is_none() && crate::commands::layer_panel_option(s, "useDefaultMasksOnFillLayers", true) {
        l.mask = Some(crate::commands::mask_at_depth(photocraft_doc::LayerMask::reveal_all(), doc.depth)?);
    }
    Ok(l)
}

/// The layer `gradient.fill.create` puts its new layer above when that isn't the active layer:
/// the topmost of several selected layers (#17516). `None` for one selected layer, and for a
/// selection with a group or a layer inside a group (not measured), which keep the active layer,
/// and for one that includes a layer with Lock All, which keeps it too (the fill would otherwise go
/// above that locked layer).
pub fn create_anchor(st: &crate::DocState) -> Option<LayerId> {
    if st.selected_layers().iter().any(|id| st.doc.layer(*id).is_some_and(|l| l.locks.all)) {
        return None;
    }
    crate::layer_place::topmost_ungrouped_selection(&st.doc, st.selected_layers())
}

/// The bake samples at k/96. A colour change between two samples can disappear (#27124).
pub(crate) const SMOOTH_SAMPLE_STEP: f32 = 1.0 / 96.0;

/// Whether Smooth draws the colours of `f` without loss. Its bake clamps them to 0..=1 and gives each point the alpha
/// of the nearest stop, so a brighter colour would be cut off and a fade by alpha become a hard edge (#27124).
pub(crate) fn smooth_keeps_colours(f: &Fill) -> bool {
    let Fill::Gradient { stops, .. } = f else { return false };
    let alpha = stops.first().map(|s| s.1.alpha);
    stops.windows(2).all(|pair| pair[0].1 == pair[1].1 || pair[1].0 - pair[0].0 >= SMOOTH_SAMPLE_STEP)
        && stops.iter().all(|(_, c)| Some(c.alpha) == alpha && c.c.iter().all(|v| (0.0..=1.0).contains(v)))
}

/// A new Gradient Fill layer's fill: Smooth method, converted for `doc` ([`fill_in_mode`]).
pub(crate) fn default_method_in_mode(f: Fill, doc: &Document) -> Fill {
    fill_in_mode(with_default_method(f), None, doc)
}

/// `f` interpolated with the Smooth method, which a new Gradient Fill layer stores (#12006), and
/// baked. Smoothness stays 0: neither Smooth's colour curve nor its opacity curve in a fill layer
/// depends on it (#27126), and another method picked later starts without smoothing.
fn with_default_method(f: Fill) -> Fill {
    with_method(f, gradient_bake::Method::Smooth)
}

/// `f` interpolated with `method` and baked. The methods other than Smooth take 100 % Smoothness, as a painted gradient
/// does (`paint.gradient`'s default) and as they were measured on a live drag (#32926).
fn with_method(f: Fill, method: gradient_bake::Method) -> Fill {
    let smoothness = if method == gradient_bake::Method::Smooth { 0.0 } else { 100.0 };
    let mut edited = f.clone();
    if let Fill::Gradient { stops, interpolation, .. } = &mut edited {
        *interpolation = Some(Box::new(GradientInterpolation::new(method.name(), smoothness, stops.clone())));
    }
    source::rebake_layer(edited, &f, &f)
}

/// Invalid ratios or methods and refused tool draws leave a pending floating selection and its History untouched.
pub(crate) fn admit_create(s: &Session, id: &str, p: &Value) -> Result<()> {
    if id != CREATE {
        return Ok(());
    }
    aspect_ratio_param(CREATE, p)?;
    source::method_param(CREATE, p)?;
    if p.get("respectTargetLocks").and_then(Value::as_bool) != Some(true) {
        return Ok(());
    }
    let d = s.active().ok_or(EngineError::NoDocument)?;
    if lock_all_refuses(d) {
        return Err(EngineError::Other(LOCK_ALL_REFUSAL.into()));
    }
    Ok(())
}

/// Whether Lock All, on a selected layer or a group around it, makes a live Gradient drag refuse to add its layer.
pub fn lock_all_refuses(state: &DocState) -> bool {
    let selected = state.selected_layers();
    // Artboard targets were not part of the Gradient tool's measured refusal.
    selected.iter().all(|&id| state.doc.artboard_of(id).is_none()) && selected.iter().any(|&id| state.doc.effective_locks(id).all)
}

/// The shared insertion rule for a newly drawn gradient and its live canvas preview.
pub fn new_layer_placement(state: &DocState, p: &Value) -> Place {
    let target = state.active_layer.and_then(|id| state.doc.layer(id));
    let Some(LayerContent::Group(group)) = target.map(|layer| &layer.content) else { return Place::AutoEditable };
    let Some(board) = &group.artboard else { return Place::AutoEditable };
    if group.expanded || board.rect != state.doc.bounds() || state.selected_layers().len() != 1 {
        return Place::AutoEditable;
    }
    let inside = |key| point(CREATE, p, key).ok().flatten().is_some_and(|[x, y]| board.rect.contains(x.floor() as i32, y.floor() as i32));
    if inside("from") && inside("to") { Place::AboveArtboard } else { Place::AutoEditable }
}

/// The empty pixel layer a live gradient turns into the Gradient fill layer: Photoshop converts
/// the active layer in place (name and place kept) instead of adding one above it when it is a
/// visible, unlocked pixel layer with no pixels and no mask (neither the layer nor a group around
/// it hidden or locked). Any other layer, and the cases not measured (hidden, locked, masked), get
/// a new layer above as before.
pub fn convert_target(doc: &Document, active: Option<LayerId>) -> Option<LayerId> {
    let l = doc.layer(active?)?;
    let LayerContent::Raster(pixels) = &l.content else { return None };
    // A lock or a hidden state on a group around the layer counts as the layer's own.
    let free = doc.effective_locks(l.id) == photocraft_doc::Locks::default() && doc.path_of(l.id).is_some_and(|p| doc.shown_at(&p));
    let plain = free && l.mask.is_none() && l.vector_mask.is_none();
    // A video layer's current frame can be empty while its other frames hold pixels.
    (plain && l.frame.is_none() && l.video.is_none() && pixels.content_bounds().is_empty()).then_some(l.id)
}

/// `new` takes the place of the empty pixel layer `old`: the id, name, label, clipping, link,
/// effects, blending options, PSD layer id, XMP packet and the PSD blocks that don't describe a
/// content kind stay (the mode and opacity are the Gradient tool's), and the layer is revealed by
/// a white mask unless the selection already masks it.
pub fn convert_in_place(doc: &mut Document, old: LayerId, mut new: Layer) -> Result<LayerId> {
    let depth = doc.depth;
    let mask = match new.mask.take() {
        Some(m) => m,
        None => crate::commands::mask_at_depth(photocraft_doc::LayerMask::reveal_all(), depth)?,
    };
    let slot = doc.layer_mut(old).ok_or(EngineError::NoLayer(old))?;
    new.id = old;
    new.name = slot.name.clone();
    new.label = slot.label;
    new.clipped = slot.clipped;
    new.link_group = slot.link_group;
    new.effects = slot.effects.clone();
    new.fill_opacity = slot.fill_opacity;
    new.excluded_channels = slot.excluded_channels;
    new.blend_if = slot.blend_if.clone();
    new.advanced = slot.advanced;
    new.psd_id = slot.psd_id;
    new.xmp = slot.xmp.clone();
    new.psd_blocks = slot.psd_blocks.iter().filter(|(k, _)| !content_block(k)).cloned().collect();
    new.mask = Some(mask);
    *slot = new;
    Ok(old)
}

/// PSD blocks that describe what a layer *is* (a fill or adjustment, a shape or vector mask, type,
/// a smart object, a frame): the converted layer is a new Gradient fill, so they would reopen it
/// as the old kind. The others (layer version, blending extras, ...) stay with the layer.
fn content_block(key: &[u8; 4]) -> bool {
    crate::vector_cmds::SHAPE_BLOCKS.contains(&key) || matches!(key, b"TySh" | b"tySh" | b"lmfx" | b"SoLd" | b"PlLd" | b"SoLE" | b"pcFr")
}

fn create(s: &mut Session, p: &Value) -> Result<Value> {
    let (layer, place) = {
        let d = s.active().ok_or(EngineError::NoDocument)?;
        if let Some(message) = create_mode_refusal(d.doc.mode) {
            return Err(EngineError::Other(message.into()));
        }
        (new_layer(s, &d.doc, p)?, new_layer_placement(d, p))
    };
    let top = s.active().and_then(create_anchor);
    let several = s.active().is_some_and(|st| st.selected_layers().len() > 1);
    let id = s.edit("New Gradient Fill Layer", |doc, active| {
        doc.selection = None;
        // Several selected layers keep the new layer above the topmost of them (#17516); only a
        // lone empty active layer is converted in place.
        let convert = convert_target(doc, *active).filter(|_| !several);
        let id = match convert {
            Some(old) => convert_in_place(doc, old, layer)?,
            None if top.is_some() => insert_new(doc, top, layer, Place::AutoEditable),
            None => insert_new(doc, *active, layer, place),
        };
        *active = Some(id);
        Ok(id)
    })?;
    // Without stops of its own the drag still draws the preset. An explicit transparency that changes the preset's ramp
    // makes a gradient of its own: the note then holds the layer's gradient, which is no library row, so a step matches
    // the actual stops. One that leaves the ramp as it is keeps the preset and its row.
    if p.get("gradient").is_some_and(Value::is_string) || p.get("stops").is_none() {
        let named = json!({"gradient": p.get("gradient")});
        let library = preset_param(s, &named, CREATE)?;
        let made = preset_param(s, p, CREATE)?;
        let preset = if crate::presets::gradients::same_layer_ramp(s, &library, &made) { library } else { made };
        // The tool's gradient keeps the row it was selected from; a named preset has none.
        let row = if p.get("gradient").is_some_and(Value::is_string) { None } else { crate::presets::gradients::tool_row(s, &preset) };
        crate::presets::gradients::note_given(s, id, &preset, row);
    }
    Ok(json!({ "layer": id.0 }))
}

const EDIT_HISTORY: &str = "Edit Gradient Fill";

/// History compares the colors the editor presents, rather than document-model tags on equivalent stops.
fn history_view(fill: &Fill) -> Fill {
    let mut view = source_view(fill);
    if let Fill::Gradient { stops, .. } = &mut view {
        for (_, color) in stops {
            let [r, g, b] = color.to_rgb();
            *color = Color::rgba(r, g, b, color.alpha);
        }
    }
    view
}

fn effective_opacity(stops: &[(f32, f32)]) -> &[(f32, f32)] {
    if stops.is_empty() { &[(0.0, 1.0), (1.0, 1.0)] } else { stops }
}

/// Compare editor-visible values, including the implicit midpoint/opacity defaults. Kept
/// source stops change when rebaked; their method and smoothness remain separate properties.
fn equivalent_history_view(mut before: Fill, mut after: Fill) -> bool {
    let (
        Fill::Gradient { stops: a, midpoints: am, opacity_stops: ao, interpolation: ai, .. },
        Fill::Gradient { stops: b, midpoints: bm, opacity_stops: bo, interpolation: bi, .. },
    ) = (&mut before, &mut after)
    else {
        return false;
    };
    let segments = a.len().max(b.len()).saturating_sub(1);
    if (0..segments).any(|i| am.get(i).copied().unwrap_or(0.5) != bm.get(i).copied().unwrap_or(0.5))
        || effective_opacity(ao) != effective_opacity(bo)
        || ai.as_ref().map(|v| (v.method.as_str(), v.smoothness)).unwrap_or(("classic", 0.0))
            != bi.as_ref().map(|v| (v.method.as_str(), v.smoothness)).unwrap_or(("classic", 0.0))
    {
        return false;
    }
    am.clear();
    bm.clear();
    ao.clear();
    bo.clear();
    *ai = None;
    *bi = None;
    before == after
}

/// A single actual property change gets a descriptive name even when a Properties commit
/// carries unchanged stop arrays/defaults. Multiple changes and other gestures keep the generic name.
fn edit_history_label(before: &Fill, after: &Fill, style_only: Option<&Fill>) -> &'static str {
    let mut before = history_view(before);
    let after = history_view(after);
    let (Fill::Gradient { style: old_style, reverse: old_reverse, .. }, Fill::Gradient { style: new_style, reverse: new_reverse, .. }) = (&before, &after)
    else {
        return EDIT_HISTORY;
    };
    if old_style != new_style {
        return if style_only.is_some_and(|expected| equivalent_history_view(history_view(expected), after)) { "Change gradient style" } else { EDIT_HISTORY };
    }
    if old_reverse != new_reverse {
        let enabled = *new_reverse;
        if let Fill::Gradient { reverse, .. } = &mut before {
            *reverse = enabled;
        }
        return if equivalent_history_view(before, after) { if enabled { "Gradient reverse on" } else { "Gradient reverse off" } } else { EDIT_HISTORY };
    }
    stop_history_label(before, after)
}

fn stop_history_label(mut before: Fill, mut after: Fill) -> &'static str {
    let (Fill::Gradient { stops: old_stops, opacity_stops: old_opacity, .. }, Fill::Gradient { stops: new_stops, opacity_stops: new_opacity, .. }) =
        (&before, &after)
    else {
        return EDIT_HISTORY;
    };
    if old_stops != new_stops {
        if old_stops.len() == new_stops.len() && old_stops.iter().zip(new_stops).all(|(a, b)| a.0 == b.0) {
            let mut changed = old_stops.iter().zip(new_stops).enumerate().filter(|(_, (a, b))| a.1 != b.1);
            let first = changed.next().map(|(i, (_, b))| (i, b.1));
            if changed.next().is_none()
                && let Some((i, color)) = first
                && let Fill::Gradient { stops, .. } = &mut before
                && let Some(stop) = stops.get_mut(i)
            {
                stop.1 = color;
                if equivalent_history_view(before, after) {
                    return "Change color stop color";
                }
            }
        }
        return EDIT_HISTORY;
    }
    let (a, b) = (effective_opacity(old_opacity), effective_opacity(new_opacity));
    if a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.0 == b.0) && a.iter().zip(b).filter(|(a, b)| a.1 != b.1).take(2).count() == 1 {
        if let Fill::Gradient { opacity_stops, .. } = &mut before {
            opacity_stops.clear();
        }
        if let Fill::Gradient { opacity_stops, .. } = &mut after {
            opacity_stops.clear();
        }
        if equivalent_history_view(before, after) {
            return "Change opacity stop opacity";
        }
    }
    EDIT_HISTORY
}

/// The isolated style result with unchanged explicit geometry kept in its original payload form.
/// Explicit geometry suppresses handle preservation in `apply_set`; it must also do so here. Compare parsed
/// geometry with parsed old values first, so a genuine second edit stays generic without mistaking normal
/// angle/percentage round trips for edits.
fn style_history_view(layer: &Layer, fill: &Fill, canvas: Rect, p: &Value, style: GradientStyle, fg: [f32; 4], bg: [f32; 4]) -> Option<Fill> {
    let Fill::Gradient { angle, scale, offset, .. } = source_view(fill) else { return None };
    let unchanged = json!({"angle":angle,"scale":scale * 100.0,"offset":[offset.0 * 100.0,offset.1 * 100.0]});
    let mut only = json!({"style":style_name(style)});
    let mut geometry = json!({});
    let mut baseline = json!({});
    for key in ["angle", "scale", "offset"] {
        if let Some(value) = p.get(key) {
            geometry[key] = value.clone();
            baseline[key] = unchanged[key].clone();
            only[key] = value.clone();
        }
    }
    if geometry.as_object().is_some_and(|value| !value.is_empty()) {
        let requested = apply_set(layer, fill, canvas, &geometry, fg, bg).ok()?;
        let unchanged = apply_set(layer, fill, canvas, &baseline, fg, bg).ok()?;
        if !equivalent_history_view(history_view(&unchanged), history_view(&requested)) {
            return None;
        }
    }
    apply_set(layer, fill, canvas, &only, fg, bg).ok()
}

fn set(s: &mut Session, p: &Value) -> Result<Value> {
    let id = layer_param(s, p)?;
    let gesture = Gesture::of(SET, p, &Gesture::SET_GESTURES)?;
    let (fill, _) = gradient_of(s, id, SET)?;
    let (fg, bg) = (s.tools.foreground, s.tools.background);
    let (layer, canvas) = {
        let d = s.active().ok_or(EngineError::NoDocument)?;
        (d.doc.layer(id).cloned().ok_or(EngineError::NoLayer(id))?, d.doc.bounds())
    };
    let new = DocTones::of(s).edited(apply_set(&layer, &fill, canvas, p, fg, bg)?, &fill);
    let edited = new != fill;
    let new = stored_fill(s, &fill, new);
    // A midpoint's drag records a state even where it leaves the gradient as it was (#17495), and so does a colour
    // stop's drag that ends back where it was, off the line short of its tear-off (#17498), and an elliptical ratio
    // drag outward past the radius (#18676).
    if (edited && new != fill) || matches!(gesture, Some(Gesture::ChangeColorSpread | Gesture::MoveColorStop | Gesture::ChangeEllipticalRatio)) {
        let label = if let Some(gesture) = gesture {
            gesture.label()
        } else {
            let style_only = style_param(SET, p)?.and_then(|style| style_history_view(&layer, &fill, canvas, p, style, fg, bg));
            let style_only = style_only.map(|only| stored_fill(s, &fill, only));
            edit_history_label(&fill, &new, style_only.as_ref())
        };
        replace_fill(s, id, label, new)?;
    }
    // The preset the stops came from, as a click in the Gradients panel notes it.
    crate::presets::gradients::note_given_by_params(s, id, p);
    describe(s, id)
}

/// The canvas gesture an edit of a gradient fill was made by, the `gesture` param of [`SET`] and [`STOP`]: the
/// History state takes its name. Without an explicit gesture, Properties panel and control-channel calls
/// derive a property label from the changed values, falling back to "Edit Gradient Fill".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gesture {
    MoveEndpoint,
    MoveGradient,
    NewColorStop,
    MoveColorStop,
    DeleteColorStop,
    ChangeColorSpread,
    /// Left or Right on the live gradient, which turns it about its start (#18678).
    ChangeGradientAngle,
    ChangeEllipticalRatio,
    ChangeStopColor,
    /// A drag of the opacity slider of the task bar's stop circle (#19546).
    ChangeOpacityStopOpacity,
    /// A drag on the canvas with the Gradient fill layer selected (#12014).
    Redraw,
}

impl Gesture {
    /// The History gestures accepted by the gradient settings command.
    const SET_GESTURES: [Self; 9] = [
        Self::MoveEndpoint,
        Self::MoveGradient,
        Self::NewColorStop,
        Self::MoveColorStop,
        Self::DeleteColorStop,
        Self::ChangeColorSpread,
        Self::ChangeGradientAngle,
        Self::ChangeEllipticalRatio,
        Self::Redraw,
    ];

    /// The gesture's `gesture` param and the name of the History state it records (the reference application's),
    /// the one place that lists them.
    const fn names(self) -> (&'static str, &'static str) {
        match self {
            Self::MoveEndpoint => ("moveEndpoint", "Move endpoint"),
            Self::MoveGradient => ("moveGradient", "Move gradient"),
            Self::NewColorStop => ("newColorStop", "New color stop"),
            Self::MoveColorStop => ("moveColorStop", "Move color stop"),
            Self::DeleteColorStop => ("deleteColorStop", "Delete color stop"),
            Self::ChangeColorSpread => ("changeColorSpread", "Change gradient color spread"),
            Self::ChangeGradientAngle => ("changeGradientAngle", "Change gradient angle"),
            Self::ChangeEllipticalRatio => ("changeEllipticalRatio", "Change elliptical ratio"),
            Self::ChangeStopColor => ("changeStopColor", "Change color stop color"),
            Self::ChangeOpacityStopOpacity => ("changeOpacityStopOpacity", "Change opacity stop opacity"),
            Self::Redraw => ("redraw", "Redraw gradient"),
        }
    }

    /// The `gesture` param that names the gesture.
    pub const fn param(self) -> &'static str {
        self.names().0
    }

    /// The name of the state the gesture records.
    const fn label(self) -> &'static str {
        self.names().1
    }

    /// The `gesture` param of `p`: `None` when the call names none.
    fn of(cmd: &str, p: &Value, allowed: &[Self]) -> Result<Option<Self>> {
        match p.get("gesture") {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(g)) => allowed.iter().copied().find(|gesture| gesture.param() == g).map(Some).ok_or_else(|| {
                let names = allowed.iter().copied().map(Self::param).collect::<Vec<_>>().join("|");
                bad(cmd, format!("unknown `gesture` `{g}` ({names})"))
            }),
            Some(_) => Err(bad(cmd, "`gesture` is a string")),
        }
    }
}

/// `new`, an edit of `fill`, as the active document stores it ([`fill_in_mode`]). A CMYK document
/// keeps colours that differ from the 8-bit ones the editors send back, so an edit can end as the
/// fill it started from.
fn stored_fill(s: &Session, fill: &Fill, new: Fill) -> Fill {
    match s.active() {
        Some(st) => fill_in_mode(new, Some(fill), &st.doc),
        None => new,
    }
}

/// Puts `new`, a [`stored_fill`], on layer `id` as one History state named `label`.
fn replace_fill(s: &mut Session, id: LayerId, label: &str, new: Fill) -> Result<()> {
    {
        let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
        check_pixels_unlocked(doc, id)?;
    }
    s.edit(label, |doc, _| {
        let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
        l.content = LayerContent::Fill(new);
        Ok(())
    })
}

/// Sorted colour stops paired with the midpoint of the segment that follows each.
fn paired(stops: &[(f32, Color)], mids: &[f32]) -> Vec<(f32, Color, f32)> {
    let mut v: Vec<(f32, Color, f32)> = stops.iter().enumerate().map(|(i, (t, c))| (*t, *c, mids.get(i).copied().unwrap_or(0.5))).collect();
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    v
}

fn unpair(v: Vec<(f32, Color, f32)>) -> (Vec<(f32, Color)>, Vec<f32>) {
    let mut v = v;
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    let n = v.len();
    let mids: Vec<f32> = v.iter().take(n.saturating_sub(1)).map(|s| s.2).collect();
    let mids = if mids.iter().all(|m| (m - 0.5).abs() < 1e-6) { Vec::new() } else { mids };
    (v.into_iter().map(|(t, c, _)| (t, c)).collect(), mids)
}

/// Applies a `gradient.fill.stop` edit to a gradient fill. Pure (see [`apply_set`]). A fill that
/// keeps Photoshop's own gradient has its stops edited, then baked again (#13557).
pub fn apply_stop(f: &Fill, p: &Value, fg: [f32; 4], bg: [f32; 4]) -> Result<Fill> {
    let view = source_view(f);
    let edited = apply_stop_to(&view, f, p, fg, bg)?;
    Ok(source::rebake_layer(edited, &view, f))
}

/// [`apply_stop`] on `view`; `rendered` is the fill as it renders, which a new stop takes its
/// colour from.
fn apply_stop_to(view: &Fill, rendered: &Fill, p: &Value, fg: [f32; 4], bg: [f32; 4]) -> Result<Fill> {
    const CMD: &str = STOP;
    let f = rendered;
    let mut out = view.clone();
    let Fill::Gradient { stops, opacity_stops, midpoints, .. } = &mut out else { return Err(bad(CMD, "not a gradient fill")) };
    let action = p.get("action").and_then(Value::as_str).ok_or_else(|| bad(CMD, "missing `action` (add|move|delete|color|opacity|midpoint)"))?;
    let opacity_kind = match p.get("kind").and_then(Value::as_str).unwrap_or("color") {
        "color" => false,
        "opacity" => true,
        o => return Err(bad(CMD, format!("unknown kind `{o}` (color|opacity)"))),
    };
    // The `index` param, checked against the `len` entries it can address (`what`, e.g.
    // "colour stop" or "segment") before any arithmetic on it: an index is untrusted and can be as
    // large as the integer type, so `i + 1` on it would overflow (#958).
    let index = |len: usize, what: &str| -> Result<usize> {
        let i =
            p.get("index").and_then(Value::as_u64).and_then(|v| usize::try_from(v).ok()).ok_or_else(|| bad(CMD, "missing `index` (a stop number from 0)"))?;
        if i >= len {
            return Err(bad(CMD, format!("no {what} {i} (there are {len})")));
        }
        Ok(i)
    };
    let location = || num(p, "location").map(|v| v.clamp(0.0, 1.0)).ok_or_else(|| bad(CMD, "missing `location` (0..1)"));
    let ramp = gf::Ramp::new(f).ok_or_else(|| bad(CMD, "not a gradient fill"))?;
    if opacity_kind {
        // Opacity stops: an empty list means "opaque" (two 100 % stops when first edited).
        let mut os = opacity_stops.clone();
        if os.is_empty() {
            os = vec![(0.0, 1.0), (1.0, 1.0)];
        }
        os.sort_by(|a, b| a.0.total_cmp(&b.0));
        let opacity = || num(p, "opacity").map(|v| (v / 100.0).clamp(0.0, 1.0)).ok_or_else(|| bad(CMD, "missing `opacity` (0..100)"));
        match action {
            "add" => {
                let t = location()?;
                let a = num(p, "opacity").map_or_else(|| ramp.sample(t)[3] / ramp_color_alpha(f, t), |v| (v / 100.0).clamp(0.0, 1.0));
                os.push((t, a.clamp(0.0, 1.0)));
            }
            "move" => {
                let i = index(os.len(), "opacity stop")?;
                let t = location()?;
                os.get_mut(i).ok_or_else(|| bad(CMD, format!("no opacity stop {i}")))?.0 = t;
            }
            "delete" => {
                let i = index(os.len(), "opacity stop")?;
                if os.len() <= 2 {
                    return Err(bad(CMD, "a gradient keeps at least 2 opacity stops"));
                }
                os.remove(i);
            }
            "opacity" => {
                let i = index(os.len(), "opacity stop")?;
                let a = opacity()?;
                os.get_mut(i).ok_or_else(|| bad(CMD, format!("no opacity stop {i}")))?.1 = a;
            }
            o => return Err(bad(CMD, format!("unknown action `{o}` for opacity stops (add|move|delete|opacity)"))),
        }
        os.sort_by(|a, b| a.0.total_cmp(&b.0));
        if os.len() > 1024 {
            return Err(bad(CMD, "too many opacity stops (max 1024)"));
        }
        *opacity_stops = os;
        return Ok(out);
    }
    let mut v = paired(stops, midpoints);
    match action {
        "add" => {
            let t = location()?;
            // A new stop takes the colour the gradient has there (Photoshop), unless given.
            let c = match p.get("color") {
                Some(c) => parse_color(c, fg, bg).ok_or_else(|| bad(CMD, "bad `color`"))?,
                None => {
                    let s = ramp.sample(t);
                    Color::rgba(s[0], s[1], s[2], ramp_color_alpha(f, t))
                }
            };
            // Splitting a segment resets its midpoint.
            if let Some(prev) = v.iter_mut().rev().find(|s| s.0 <= t) {
                prev.2 = 0.5;
            }
            v.push((t, c, 0.5));
            if v.len() > 1024 {
                return Err(bad(CMD, "too many colour stops (max 1024)"));
            }
        }
        "move" => {
            let i = index(v.len(), "colour stop")?;
            let t = location()?;
            v.get_mut(i).ok_or_else(|| bad(CMD, format!("no colour stop {i}")))?.0 = t;
        }
        "delete" => {
            let i = index(v.len(), "colour stop")?;
            if v.len() <= 2 {
                return Err(bad(CMD, "a gradient keeps at least 2 colour stops"));
            }
            v.remove(i);
        }
        "color" => {
            let i = index(v.len(), "colour stop")?;
            let c = p.get("color").and_then(|c| parse_color(c, fg, bg)).ok_or_else(|| bad(CMD, "missing or bad `color`"))?;
            v.get_mut(i).ok_or_else(|| bad(CMD, format!("no colour stop {i}")))?.1 = c;
        }
        "midpoint" => {
            // Segment `i` runs from stop `i` to stop `i + 1`, so there is one fewer than stops.
            let i = index(v.len().saturating_sub(1), "segment")?;
            let m = num(p, "location").ok_or_else(|| bad(CMD, "missing `location` (0..1 of the segment)"))?.clamp(0.05, 0.95);
            v.get_mut(i).ok_or_else(|| bad(CMD, format!("no segment {i}")))?.2 = m;
        }
        o => return Err(bad(CMD, format!("unknown action `{o}` (add|move|delete|color|midpoint)"))),
    }
    let (st, mids) = unpair(v);
    *stops = st;
    *midpoints = mids;
    Ok(out)
}

/// The colour stops' own alpha at `t` (without the opacity stops).
fn ramp_color_alpha(f: &Fill, t: f32) -> f32 {
    let Fill::Gradient { stops, midpoints, .. } = f else { return 1.0 };
    let bare = Fill::Gradient {
        aspect_ratio: 1.0,
        stops: stops.clone(),
        angle: 0.0,
        scale: 1.0,
        style: GradientStyle::Linear,
        reverse: false,
        opacity_stops: Vec::new(),
        midpoints: midpoints.clone(),
        offset: (0.0, 0.0),
        dither: false,
        align: true,
        interpolation: None,
    };
    gf::Ramp::new(&bare).map_or(1.0, |r| r.sample(t)[3]).max(1e-6)
}

fn stop(s: &mut Session, p: &Value) -> Result<Value> {
    let id = layer_param(s, p)?;
    let gesture = Gesture::of(STOP, p, &[Gesture::ChangeStopColor, Gesture::ChangeOpacityStopOpacity])?;
    let (fill, _) = gradient_of(s, id, STOP)?;
    let new = DocTones::of(s).edited(apply_stop(&fill, p, s.tools.foreground, s.tools.background)?, &fill);
    let edited = new != fill;
    let new = stored_fill(s, &fill, new);
    if edited && new != fill {
        let label = gesture.map_or_else(|| edit_history_label(&fill, &new, None), Gesture::label);
        replace_fill(s, id, label, new)?;
    }
    describe(s, id)
}

/// A gradient fill layer's settings as JSON (`gradient.fill.get`).
///
/// A fill that keeps Photoshop's own gradient (#13557) describes its stops, midpoints and
/// transparency, with its `method` and `smoothness` (0..100).
pub fn describe_fill(f: &Fill, frame: Rect) -> Value {
    let view = source_view(f);
    let Fill::Gradient { aspect_ratio, stops, angle, scale, style, reverse, opacity_stops, midpoints, offset, dither, align, interpolation } = &view else {
        return Value::Null;
    };
    let (from, to) = gf::handles(*style, *angle, *scale, *offset, frame);
    let mut v = json!({
        "style": style_name(*style),
        "angle": angle,
        "scale": scale * 100.0,
        "aspectRatio": aspect_ratio,
        "offset": [offset.0 * 100.0, offset.1 * 100.0],
        "reverse": reverse,
        "dither": dither,
        "align": align,
        "from": from,
        "to": to,
        "stops": stops.iter().map(|(t, c)| json!([t, hex(c)])).collect::<Vec<_>>(),
        "transparency": opacity_stops.iter().map(|(t, a)| json!([t, a * 100.0])).collect::<Vec<_>>(),
        "midpoints": midpoints,
    });
    if let Some(src) = interpolation {
        v["method"] = json!(src.method);
        v["smoothness"] = json!(src.smoothness);
    }
    v
}

fn describe(s: &Session, id: LayerId) -> Result<Value> {
    let (f, frame) = gradient_of(s, id, GET)?;
    let mut v = describe_fill(&f, frame);
    v["layer"] = json!(id.0);
    Ok(v)
}

fn get(s: &mut Session, p: &Value) -> Result<Value> {
    let id = layer_param(s, p)?;
    describe(s, id)
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: CREATE,
            label: "Gradient (Live)",
            menu: &[],
            shortcut: None,
            params: r##"{"from":[x,y],"to":[x,y],"style":"linear|radial|angle|reflected|diamond"="linear","aspectRatio":1..20? (default 1),"gradient":preset name?,"stops":[[t,"#rrggbb"|"foreground"|"background"],…]?,"transparency":[[t,0..100],…]? (default: the current gradient),"reverse":bool=false,"dither":bool=true,"method":"classic|perceptual|linear|smooth|stripes"="smooth","opacity":0..100=100,"mode":"normal|multiply|…"="normal","respectTargetLocks":bool=false (use the Gradient tool's Lock All refusal)} → {"layer":id}; a Gradient Fill layer above the active layer, masked by the selection"##,
            enabled: has_doc,
            run: create,
            journal: true,
        },
        CommandSpec {
            id: SET,
            label: "Edit Gradient Fill",
            menu: &[],
            shortcut: None,
            params: r##"{"layer":id?,"from":[x,y]?,"to":[x,y]?,"style":"linear|radial|angle|reflected|diamond"?,"angle":deg?,"scale":%?,"aspectRatio":1..20?,"offset":[x%,y%]?,"reverse":bool?,"dither":bool?,"align":bool?,"stops":[[t,"#rrggbb"|"#rrggbbaa"|[r,g,b,a]|"foreground"|"background"],…]?,"transparency":[[t,0..100],…]?,"midpoints":[0.05..0.95 per segment]?,"method":"classic|perceptual|linear|smooth|stripes"?,"smoothness":0..100? (Photoshop's interpolation: stops, midpoints and transparency are then baked into the rendered gradient; classic with 0 renders them as they are),"gesture":"moveEndpoint|moveGradient|newColorStop|moveColorStop|deleteColorStop|changeColorSpread|changeEllipticalRatio|changeGradientAngle|redraw"?,"preset":name? (with `stops`: the Gradients panel preset they were taken from, which gradient.fill.nextPreset then starts from; as for gradient.presets.select it can be qualified by `group` or `presetPath`),"group":name? (qualifies the preset),"presetPath":[names]? (exact row path)} → the gradient (see gradient.fill.get); `gesture` names the canvas gesture and so its History state, as the reference names it; without it a style-only change records Change gradient style, a reverse-only one Gradient reverse on / Gradient reverse off, a single colour stop colour Change color stop color, a single opacity stop opacity Change opacity stop opacity, anything else Edit Gradient Fill; a `changeColorSpread`, `moveColorStop` or `changeEllipticalRatio` records a state even where the gradient is unchanged"##,
            enabled: has_gradient_fill,
            run: set,
            journal: true,
        },
        CommandSpec {
            id: STOP,
            label: "Edit Gradient Stop",
            menu: &[],
            shortcut: None,
            params: r##"{"layer":id?,"action":"add|move|delete|color|opacity|midpoint","kind":"color|opacity"="color","index":stop (midpoint: segment) number,"location":0..1 (midpoint: of the segment),"color":"#rrggbb"|[r,g,b,a]|"foreground"|"background" (add: default the colour there),"opacity":0..100,"gesture":"changeStopColor|changeOpacityStopOpacity"?} → the gradient; `gesture` names the canvas gesture and so its History state (the Color Picker of a stop on the canvas, the opacity slider of the task bar's stop circle), as the reference names it; without it a single colour stop colour change records Change color stop color, a single opacity stop opacity change Change opacity stop opacity, anything else Edit Gradient Fill"##,
            enabled: has_gradient_fill,
            run: stop,
            journal: true,
        },
        CommandSpec {
            id: GET,
            label: "Gradient Fill Settings",
            menu: &[],
            shortcut: None,
            params: r##"{"layer":id?} → {"style","angle","scale":%,"aspectRatio":ratio,"offset":[%,%],"reverse","dither","align","from":[x,y],"to":[x,y],"stops":[[t,"#hex"]],"transparency":[[t,%]],"midpoints":[…],"method"?,"smoothness"?} (a gradient read from a PSD with Smoothness or a method: Photoshop's own stops, not the baked ones)"##,
            enabled: has_gradient_fill,
            run: get,
            journal: false,
        },
    ]
}

#[cfg(test)]
#[path = "gradient_fill_default_mask_tests.rs"]
mod gradient_fill_default_mask_tests;

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "../gradient_live_collapsed_artboard_tests.rs"]
mod gradient_live_collapsed_artboard_tests;

#[cfg(test)]
#[path = "../gradient_fill_cmyk_profile_tests.rs"]
mod gradient_fill_cmyk_profile_tests;

#[cfg(test)]
#[path = "gradient_fill_selection_tests.rs"]
mod gradient_fill_selection_tests;

#[cfg(test)]
#[path = "gradient_fill_menu_method_tests.rs"]
mod gradient_fill_menu_method_tests;

#[cfg(test)]
#[path = "gradient_fill_method_tests.rs"]
mod gradient_fill_method_tests;

#[cfg(test)]
#[path = "gradient_fill_mode_refusal_tests.rs"]
mod gradient_fill_mode_refusal_tests;

#[cfg(test)]
#[path = "gradient_fill_smooth_transparency_tests.rs"]
mod gradient_fill_smooth_transparency_tests;

#[cfg(test)]
#[path = "gradient_fill_history_names_tests.rs"]
mod gradient_fill_history_names_tests;

#[cfg(test)]
#[path = "gradient_fill_multi_select_tests.rs"]
mod gradient_fill_multi_select_tests;

#[cfg(test)]
#[path = "gradient_fill_fg_bg_stops_tests.rs"]
mod gradient_fill_fg_bg_stops_tests;

#[cfg(test)]
#[path = "gradient_fill_redraw_history_name_tests.rs"]
mod gradient_fill_redraw_history_name_tests;

#[cfg(test)]
#[path = "gradient_fill_elliptical_ratio_tests.rs"]
mod gradient_fill_elliptical_ratio_tests;
