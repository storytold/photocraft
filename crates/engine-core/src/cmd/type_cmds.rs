//! `type.*` commands: create and edit type (text) layers.
//!
//! Text offsets in parameters and results are **character** indices (Unicode scalar values),
//! so JSON clients never split a UTF-8 sequence. Sizes, leading, indents and spacing are in
//! points (converted with the document resolution); tracking is in 1/1000 em; positions and
//! boxes are document pixels. Every edit re-renders the layer with `photocraft-text` and
//! regenerates its PSD `TySh` data, so the layer saves as editable text.

use std::sync::Arc;

use photocraft_color::{Color, ColorMode, PixelFormat};
use photocraft_doc::text::{
    AntiAlias, Caps, CharStyle, Digits, FontBaseline, FontFeature, FontVariation, Kerning, Kinsoku, ListMarker, ListStyle, Mojikumi, Numbering, Orientation,
    ParagraphRun, ParagraphStyle, SpacingRange, TextAlign, TextDirection, TextRun, TextShape,
};
use photocraft_doc::{Affine, Document, Layer, LayerContent, LayerId, TextLayer};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

fn has_doc(s: &Session) -> std::result::Result<(), String> {
    s.active().map(|_| ()).ok_or_else(|| "no document open".into())
}

fn layer_id(s: &Session, p: &Value) -> Result<LayerId> {
    crate::commands::layer_param(s, p)
}

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

fn f32p(p: &Value, k: &str) -> Option<f32> {
    p.get(k).and_then(Value::as_f64).map(|v| v as f32).filter(|v| v.is_finite())
}

fn color(v: &Value) -> Option<Color> {
    match v {
        Value::Array(a) if a.len() >= 3 => {
            let c: Vec<f32> = a.iter().map(|x| x.as_f64().unwrap_or(0.0) as f32).collect();
            c.iter().take(4).all(|v| v.is_finite()).then(|| Color::rgba(c[0], c[1], c[2], c.get(3).copied().unwrap_or(1.0)))
        }
        Value::String(s) => {
            let s = s.trim_start_matches('#');
            let h = |i: usize| s.get(i..i + 2).and_then(|x| u8::from_str_radix(x, 16).ok()).map(|v| f32::from(v) / 255.0);
            match s.len() {
                6 => Some(Color::rgb(h(0)?, h(2)?, h(4)?)),
                8 => Some(Color::rgba(h(0)?, h(2)?, h(4)?, h(6)?)),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Normalises line breaks to `\n`.
pub(crate) fn norm_text(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

fn byte_at(text: &str, ci: usize) -> usize {
    text.char_indices().nth(ci).map_or(text.len(), |(b, _)| b)
}

fn char_at(text: &str, bi: usize) -> usize {
    text[..bi.min(text.len())].chars().count()
}

/// `range: [start, end]` in characters → byte range (whole text when absent).
fn range_param(text: &str, p: &Value) -> (usize, usize) {
    match p.get("range").and_then(Value::as_array) {
        Some(r) if r.len() == 2 => {
            let a = r[0].as_u64().unwrap_or(0) as usize;
            let b = r[1].as_u64().unwrap_or(a as u64) as usize;
            let (a, b) = (a.min(b), a.max(b));
            (byte_at(text, a), byte_at(text, b))
        }
        _ => (0, text.len()),
    }
}

/// Photoshop's manual kerning range (1/1000 em).
pub const KERN_MIN: f64 = -1000.0;
pub const KERN_MAX: f64 = 10_000.0;
/// Minimum for the legacy size-step path and Reset Character.
pub const TYPE_SIZE_MIN_PT: f64 = 0.01;
const TYPE_STYLE_SIZE_MIN_PT: f32 = 0.01;
pub const TYPE_SIZE_MAX_PT: f64 = 1296.0;
pub const TRACKING_MIN: f64 = -1000.0;
pub const TRACKING_MAX: f64 = 10_000.0;
/// Photoshop's horizontal and vertical scale range, in percent.
pub const SCALE_MAX_PERCENT: f64 = 1000.0;

/// Validates the `kerning` key of character params: a number in [`KERN_MIN`]..=[`KERN_MAX`] or
/// `"metrics"`, `"optical"`, `"off"` (`"none"`, `"0"`).
pub fn check_kerning(p: &Value) -> std::result::Result<(), String> {
    match p.get("kerning") {
        None => Ok(()),
        Some(Value::Number(n)) => match n.as_f64() {
            Some(k) if (KERN_MIN..=KERN_MAX).contains(&k) => Ok(()),
            _ => Err(format!("kerning must be between {KERN_MIN} and {KERN_MAX} (1/1000 em)")),
        },
        Some(Value::String(v)) if matches!(v.to_ascii_lowercase().as_str(), "metrics" | "optical" | "off" | "none" | "0") => Ok(()),
        Some(_) => Err("kerning must be a number (1/1000 em) or \"metrics\", \"optical\" or \"off\"".into()),
    }
}

/// Whether `size` (points) is a type size the engine keeps. Sizes are stored as `f32`, and the controls send that
/// `f32` widened to a number: 0.01 as an `f32` reads just below the 0.01 it was typed as. So the check runs in the
/// `f32` domain the size is kept in, as the step keys' clamp does.
pub fn type_size_in_range(size: f64) -> bool {
    size.is_finite() && (TYPE_SIZE_MIN_PT as f32..=TYPE_SIZE_MAX_PT as f32).contains(&(size as f32))
}

/// The hyphenation limits of a paragraph that are whole numbers (#29151), each with its smallest and largest value.
/// `hyphenateWordSize` is the stored word length, one more than the reference shows (2 to 25).
const HYPHENATION_COUNTS: [(&str, u32, u32); 4] =
    [("hyphenateWordSize", 3, 26), ("hyphenateAfterFirst", 1, 15), ("hyphenateBeforeLast", 1, 15), ("hyphenateLimit", 0, 25)];

/// The widest hyphenation zone (720 pica).
const HYPHENATION_ZONE_MAX: f64 = 8640.0;

/// `v` as a whole number from `min` to `max`.
fn count_in(v: &Value, min: u32, max: u32) -> Option<u32> {
    v.as_f64().filter(|n| n.fract() == 0.0 && (f64::from(min)..=f64::from(max)).contains(n)).map(|n| n as u32)
}

/// The paragraph spacing keys (#29156), each with its limits.
const SPACING_KEYS: [(&str, (f32, f32)); 3] =
    [("wordSpacing", SpacingRange::WORD_LIMITS), ("letterSpacing", SpacingRange::LETTER_LIMITS), ("glyphScaling", SpacingRange::GLYPH_LIMITS)];

/// The value of a spacing key: `{"minimum":80,"desired":100,"maximum":133}`, in percent.
fn spacing_range(key: &str, v: &Value, limits: (f32, f32)) -> std::result::Result<SpacingRange, String> {
    let share = |name: &str| v.get(name).and_then(Value::as_f64).map(|percent| (percent / 100.0) as f32);
    let range = match (v.as_object().map(serde_json::Map::len), share("minimum"), share("desired"), share("maximum")) {
        (Some(3), Some(minimum), Some(desired), Some(maximum)) => SpacingRange { minimum, desired, maximum },
        _ => return Err(format!("{key} must be an object with the numbers \"minimum\", \"desired\" and \"maximum\" (percent)")),
    };
    if range.is_valid(limits) {
        Ok(range)
    } else {
        Err(format!("{key} must be between {} and {} %, with minimum <= desired <= maximum", limits.0 * 100.0, limits.1 * 100.0))
    }
}

/// Refuses a spacing key that is malformed, out of order or outside its limits, rather than ignoring it.
pub fn check_spacing(p: &Value) -> std::result::Result<(), String> {
    for (key, limits) in SPACING_KEYS {
        if let Some(v) = p.get(key) {
            spacing_range(key, v, limits)?;
        }
    }
    Ok(())
}

/// Refuses an `autoLeading` below 0 % or above 500 % (negative values run lines upwards, huge ones push them out of the
/// box), hyphenation limits outside their ranges, a `hyphenateCapitalized` or `hangingPunctuation` that is no
/// boolean, which would set nothing, and unknown `kinsoku` and `mojikumi` names.
fn check_paragraph(p: &Value) -> std::result::Result<(), String> {
    match p.get("autoLeading").filter(|v| !v.is_null()) {
        Some(v) if !v.as_f64().is_some_and(|x| (0.0..=500.0).contains(&x)) => return Err("autoLeading must be between 0 and 500 %".into()),
        _ => {}
    }
    for (key, min, max) in HYPHENATION_COUNTS {
        if p.get(key).is_some_and(|v| count_in(v, min, max).is_none()) {
            return Err(format!("{key} must be a whole number between {min} and {max}"));
        }
    }
    if p.get("hyphenationZone").is_some_and(|v| !v.as_f64().is_some_and(|z| (0.0..=HYPHENATION_ZONE_MAX).contains(&z))) {
        return Err(format!("hyphenationZone must be between 0 and {HYPHENATION_ZONE_MAX}"));
    }
    for key in ["hyphenateCapitalized", "hangingPunctuation"] {
        if p.get(key).is_some_and(|v| !v.is_boolean()) {
            return Err(format!("{key} must be true or false"));
        }
    }
    check_kinsoku_mojikumi(p)
}

/// Refuses paragraph values outside their ranges.
fn check_paragraph_values(p: &Value) -> std::result::Result<(), String> {
    check_paragraph(p)?;
    check_spacing(p)
}

/// Refuses an `antialias` that names no method, instead of reading it as Smooth (#32314). `null` keeps the layer's own.
fn check_antialias(p: &Value) -> std::result::Result<(), String> {
    match p.get("antialias").filter(|v| !v.is_null()) {
        Some(v) if !matches!(v.as_str(), Some("none" | "sharp" | "crisp" | "strong" | "smooth" | "windows" | "windowsLcd")) => {
            Err("antialias must be none, sharp, crisp, strong, smooth, windows or windowsLcd".into())
        }
        _ => Ok(()),
    }
}

/// The `check_params` hook: an `autoLeading`, a hyphenation limit or a spacing outside its range, a `hyphenateCapitalized`
/// or `hangingPunctuation` that is no boolean, a `kinsoku` or `mojikumi` it cannot take, a `type.edit` `antialias` that names no
/// method, or a `paragraph` to paste that cannot be applied, is refused before a floating selection drops, so a refused
/// call changes nothing and adds no History step. The commands check it again when they run (direct callers).
pub(crate) fn check_params(s: &Session, id: &str, p: &Value) -> Result<()> {
    if id == "type.pasteTextAttributes" {
        check_pasted_paragraph(p).map_err(|m| bad(id, m))?;
        return check_paste_target_shape(s, p);
    }
    if !matches!(id, "type.create" | "type.createSelection" | "type.setStyle" | "type.edit") {
        return Ok(());
    }
    // `type.edit` takes paragraph keys only in its `paragraph` object: a top-level or per-run one is not read.
    if id == "type.edit" {
        check_antialias(p).map_err(|m| bad(id, m))?;
        return match p.get("paragraph") {
            Some(para) => check_paragraph_values(para).map_err(|m| bad(id, format!("paragraph: {m}"))),
            None => Ok(()),
        };
    }
    check_paragraph_values(p).map_err(|m| bad(id, m))
}

/// Validates text metrics (size, tracking, leading, baseline shift, scales) that can otherwise
/// exceed the rasterizer's supported range or overflow `f32`, which a .pcraft manifest cannot hold,
/// and the superscript/subscript `baseline`, so a typo is an error rather than a reset to Normal.
/// Also the paragraph keys [`check_paragraph_values`] reads: for the places that take character and paragraph keys together
/// (new layers, `type.setStyle`, the Type tool's defaults). Character-only places (a run, pasted text
/// attributes) use [`check_char_metrics`], which does not read the paragraph-only fields.
pub fn check_size_tracking(p: &Value) -> std::result::Result<(), String> {
    check_paragraph_values(p)?;
    check_char_metrics(p)
}

/// [`check_size_tracking`] without the paragraph values, for character-only parameters.
pub(crate) fn check_char_metrics(p: &Value) -> std::result::Result<(), String> {
    if let Some(v) = p.get("size") {
        match v.as_f64() {
            Some(size) if type_size_in_range(size) => {}
            _ => return Err(format!("size must be between {TYPE_SIZE_MIN_PT} and {TYPE_SIZE_MAX_PT} pt")),
        }
    }
    if let Some(v) = p.get("tracking") {
        match v.as_f64() {
            Some(tracking) if tracking.is_finite() && (TRACKING_MIN..=TRACKING_MAX).contains(&tracking) => {}
            _ => return Err(format!("tracking must be between {TRACKING_MIN} and {TRACKING_MAX} (1/1000 em)")),
        }
    }
    if let Some(v) = p.get("tsume")
        && !v.as_f64().is_some_and(|share| (0.0..=100.0).contains(&share))
    {
        return Err("tsume must be between 0 and 100 %".into());
    }
    if let Some(v) = p.get("leading") {
        let (min, max) = (f64::from(LEADING_MIN_PT), f64::from(LEADING_MAX_PT));
        match v {
            Value::Null => {}
            Value::String(a) if a == "auto" => {}
            Value::Number(n) if n.as_f64().is_some_and(|x| x.is_finite() && (min..=max).contains(&x)) => {}
            _ => return Err(format!("leading must be between {min} and {max} pt, or \"auto\"")),
        }
    }
    if let Some(v) = p.get("baselineShift") {
        let max = f64::from(BASELINE_SHIFT_MAX_PT);
        match v.as_f64() {
            Some(shift) if shift.is_finite() && shift.abs() <= max => {}
            _ => return Err(format!("baselineShift must be between -{max} and {max} pt")),
        }
    }
    if let Some(v) = p.get("baseline").filter(|v| !v.is_null())
        && !matches!(v.as_str(), Some("normal" | "superscript" | "subscript"))
    {
        return Err("baseline must be \"normal\", \"superscript\" or \"subscript\"".into());
    }
    if let Some(v) = p.get("digits").filter(|v| !v.is_null())
        && v.as_str().and_then(digits_of).is_none()
    {
        return Err(format!("digits must be one of {DIGIT_NAMES}"));
    }
    for key in ["horizontalScale", "verticalScale"] {
        if let Some(v) = p.get(key) {
            match v.as_f64() {
                Some(scale) if scale.is_finite() && (0.0..=SCALE_MAX_PERCENT).contains(&scale) => {}
                _ => return Err(format!("{key} must be between 0 and {SCALE_MAX_PERCENT} %")),
            }
        }
    }
    Ok(())
}

/// Whether `p` asks for nothing but a vertical scale of 0 %, which the reference application
/// ignores: every value and the history stay as they were (#17962).
fn only_zero_vertical_scale(p: &Value) -> bool {
    let Some(params) = p.as_object() else { return false };
    params.get("verticalScale").and_then(Value::as_f64) == Some(0.0)
        && params.keys().all(|key| matches!(key.as_str(), "layer" | "layers" | "range" | "coalesce" | "metricsAsShown" | "verticalScale"))
}

/// PostScript coordinates are 16.16 fixed. A nearby but different coordinate is a custom instance.
fn axis_matches(a: f32, b: f32) -> bool {
    (f64::from(a) * 65536.0).round() == (f64::from(b) * 65536.0).round()
}

/// Effective user-space coordinate of `s` on `tag` (`s.variations`, `wght`/`ital`, or `default`).
fn effective_axis_coord(s: &CharStyle, tag: &str, min: f32, default: f32, max: f32) -> f32 {
    if !min.is_finite() || !max.is_finite() || min > max {
        return default;
    }
    let v = s.variations.iter().find(|v| v.axis == tag).map(|v| v.value).unwrap_or_else(|| match tag {
        "wght" => f32::from(s.weight),
        "ital" if s.italic => max,
        _ => default,
    });
    let d = default.clamp(min, max);
    if v.is_finite() { v.clamp(min, max) } else { d }
}

/// Synchronizes variation coordinates of a variable-font [`photocraft_text::NamedInstance`] onto `s`:
/// clears any prior slider overrides on the owning face's axes (including `wght` and `opsz`) so stale
/// edits never override the picked instance, and stores only non-default coordinates (or fractional
/// `wght` that `s.weight` cannot represent) so `s` stays minimal.
fn sync_instance_variations(s: &mut CharStyle, faces: &[photocraft_text::FaceInfo], inst: &photocraft_text::NamedInstance) {
    let Some(face) = faces.get(inst.face_index) else { return };
    for (tag, _, default, _) in &face.axes {
        s.variations.retain(|v| &v.axis != tag);
        let Some((_, val)) = inst.axes.iter().find(|(t, _)| t == tag) else {
            continue;
        };
        if tag == "wght" {
            if !axis_matches(*val, f32::from(s.weight)) {
                s.variations.push(FontVariation { axis: tag.clone(), value: *val });
            }
            continue;
        }
        if !axis_matches(*val, *default) {
            s.variations.push(FontVariation { axis: tag.clone(), value: *val });
        }
    }
}

/// Whether `face` can serve `s.weight`. A face with a `wght` axis is checked through its axis coordinates.
fn face_weight_matches(face: &photocraft_text::FaceInfo, s: &CharStyle) -> bool {
    face.axes.iter().any(|(tag, ..)| tag == "wght") || face.weight.round() as u16 == s.weight
}

/// Resolve a family/style request against installed faces. Axis edits stay on their owning
/// variable face, even when a static sibling has exactly the same CSS weight and slant.
/// Returns `(postscript_name, style)` when an exact static face, named instance, or variable face matches.
fn installed_postscript_for(
    fonts: &mut photocraft_text::FontDb,
    s: &CharStyle,
    owner: Option<usize>,
    requested_style: Option<&str>,
) -> Option<(Option<String>, String)> {
    let faces = fonts.faces(&s.font_family);
    if owner.is_none()
        && let Some(face) = faces
            .iter()
            .filter(|f| f.axes.is_empty() && f.italic == s.italic && f.weight.round() as u16 == s.weight)
            .min_by_key(|f| (requested_style.is_some_and(|name| !f.style.eq_ignore_ascii_case(name)), !f.style.eq_ignore_ascii_case("Regular")))
    {
        return Some((face.postscript_name.clone(), face.style.clone()));
    }
    if faces.iter().all(|f| f.axes.is_empty()) {
        return None;
    }
    let auto_opsz = !s.variations.iter().any(|v| v.axis == "opsz");
    let supports_requested_axes = |face: &photocraft_text::FaceInfo| {
        s.variations.iter().all(|v| {
            if !v.value.is_finite() {
                return true;
            }
            let reaches = |f: &photocraft_text::FaceInfo| {
                f.axes.iter().any(|(t, min, _, max)| t == &v.axis && min.is_finite() && max.is_finite() && (*min..=*max).contains(&v.value))
            };
            !faces.iter().any(reaches) || reaches(face)
        })
    };
    if let Some(inst) = fonts
        .named_instances(&s.font_family)
        .into_iter()
        .filter(|inst| {
            if owner.is_some_and(|index| index != inst.face_index) || inst.italic != s.italic {
                return false;
            }
            let Some(face) = faces.get(inst.face_index) else { return false };
            if !face_weight_matches(face, s) || (owner.is_none() && !supports_requested_axes(face)) {
                return false;
            }
            if auto_opsz && face.axes.iter().any(|(tag, ..)| tag == "opsz") {
                return false;
            }
            face.axes.iter().all(|(tag, min, default, max)| {
                let coord = inst.axes.iter().find(|(t, _)| t == tag).map_or(*default, |(_, v)| *v);
                axis_matches(effective_axis_coord(s, tag, *min, *default, *max), coord)
            })
        })
        .min_by_key(|inst| (requested_style.is_some_and(|name| !inst.style.eq_ignore_ascii_case(name)), !inst.style.eq_ignore_ascii_case("Regular")))
        && inst.postscript_name.is_some()
    {
        return Some((inst.postscript_name, inst.style));
    }
    for (i, face) in faces.iter().enumerate() {
        if face.axes.is_empty()
            || !face_weight_matches(face, s)
            || (owner.is_none() && !supports_requested_axes(face))
            || owner.map_or(face.italic != s.italic, |index| i != index)
        {
            continue;
        }
        let coords = || face.axes.iter().map(|(tag, min, default, max)| (tag.as_str(), effective_axis_coord(s, tag, *min, *default, *max), *default));
        if coords().all(|(_, v, default)| axis_matches(v, default)) {
            if face.postscript_name.is_some() {
                return Some((face.postscript_name.clone(), face.style.clone()));
            }
        } else if owner.is_some() {
            // A split family can give two variable files the same prefix. A real face name
            // plus per-run coordinates also covers that ambiguity and the 127-byte name limit.
            let unique = faces.iter().filter(|f| f.variation_prefix == face.variation_prefix).count() == 1;
            let custom = if unique {
                face.variation_postscript(
                    coords().filter(|(tag, v, d)| !axis_matches(*v, *d) || s.variations.iter().any(|axis| axis.axis == *tag)).map(|(tag, v, _)| (tag, v)),
                )
            } else {
                None
            };
            let ps = custom.or_else(|| face.postscript_name.clone());
            if ps.is_some() {
                return Some((ps, String::new()));
            }
        }
    }
    None
}

fn installed_postscript(s: &CharStyle, requested_style: Option<&str>) -> Option<String> {
    let mut shared = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
    installed_postscript_for(&mut shared.fonts, s, None, requested_style).and_then(|(ps, _)| ps)
}

/// Photoshop's leading range in points.
pub const LEADING_MIN_PT: f32 = 0.01;
pub const LEADING_MAX_PT: f32 = 5000.0;
/// Photoshop's baseline shift range in points (either direction).
pub const BASELINE_SHIFT_MAX_PT: f32 = 5000.0;
/// The relative character steps `type.setStyle` accepts, with the largest step allowed.
const STEP_KEYS: [(&str, f64); 3] = [("leadingBy", 5000.0), ("baselineShiftBy", 10_000.0), ("trackingBy", 11_000.0)];

/// Validates the relative steps (`leadingBy`, `baselineShiftBy`, `trackingBy`): finite numbers
/// no larger than the whole range they move through.
pub fn check_steps(p: &Value) -> std::result::Result<(), String> {
    for (key, max) in STEP_KEYS {
        if let Some(v) = p.get(key) {
            match v.as_f64() {
                Some(by) if by.is_finite() && by.abs() <= max => {}
                _ => return Err(format!("{key} must be a number between -{max} and {max}")),
            }
        }
    }
    Ok(())
}

/// Starting value in stored points for a relative leading step.
pub fn leading_step_base(style: &CharStyle, auto_leading: f32) -> f32 {
    let auto = if auto_leading.is_finite() && auto_leading > 0.0 { auto_leading } else { ParagraphStyle::default().auto_leading };
    let base = style.leading_pt.unwrap_or(auto * style.size_pt);
    if base.is_finite() { base } else { 0.0 }
}

/// Relative character steps (Photoshop's ⌥↑/↓ leading, ⇧⌥↑/↓ baseline shift and ⌥←/→ tracking
/// over a selection): every character moves from its own value, so mixed values keep their
/// differences. Auto leading starts from the value layout uses, the paragraph's auto-leading
/// percentage of the character's size. Results are clamped to Photoshop's ranges. Returns true
/// if any step key was present.
fn step_char_metrics(t: &mut TextLayer, a: usize, b: usize, p: &Value) -> bool {
    let leading_by = f32p(p, "leadingBy").filter(|v| v.is_finite());
    let shift_by = f32p(p, "baselineShiftBy").filter(|v| v.is_finite());
    let tracking_by = f32p(p, "trackingBy").filter(|v| v.is_finite());
    if leading_by.is_none() && shift_by.is_none() && tracking_by.is_none() {
        return false;
    }
    let paragraphs = t.paragraph_runs();
    let default_auto = ParagraphStyle::default().auto_leading;
    // Each paragraph's share of `a..b`, with the auto leading it lays out with.
    let mut pieces = Vec::new();
    let mut at = 0usize;
    for pr in &paragraphs {
        let (ps, pe) = (at, at.saturating_add(pr.len));
        at = pe;
        let (pa, pb) = (a.clamp(ps, pe), b.clamp(ps, pe));
        if pa < pb {
            pieces.push((pa, pb, pr.style.auto_leading));
        }
    }
    if at < b {
        pieces.push((a.max(at), b, default_auto));
    }
    if t.text.is_empty() {
        // Empty text: the step sets the style the next typed characters get.
        pieces = vec![(0, 0, paragraphs.first().map_or(default_auto, |r| r.style.auto_leading))];
    }
    for (pa, pb, auto) in pieces {
        style_range(t, pa, pb, &|st| {
            if let Some(by) = leading_by {
                st.leading_pt = Some((leading_step_base(st, auto) + by).clamp(LEADING_MIN_PT, LEADING_MAX_PT));
            }
            if let Some(by) = shift_by {
                let base = if st.baseline_shift_pt.is_finite() { st.baseline_shift_pt } else { 0.0 };
                st.baseline_shift_pt = (base + by).clamp(-BASELINE_SHIFT_MAX_PT, BASELINE_SHIFT_MAX_PT);
            }
            if let Some(by) = tracking_by {
                let base = if st.tracking.is_finite() { st.tracking } else { 0.0 };
                st.tracking = (base + by).clamp(TRACKING_MIN as f32, TRACKING_MAX as f32);
            }
        });
    }
    true
}

/// Applies character-style keys from JSON. Returns true if any key was present.
pub fn apply_char_props(s: &mut CharStyle, p: &Value) -> bool {
    let mut any = apply_font_props(s, p);
    any |= apply_char_values(s, p);
    any |= apply_char_features(s, p);
    any
}

fn apply_font_props(s: &mut CharStyle, p: &Value) -> bool {
    let mut any = false;
    let mut hit = |b: bool| any |= b;
    let font_key = ["font", "family", "fontStyle", "weight", "italic"].iter().any(|k| p.get(k).is_some());
    let family = p.get("font").or_else(|| p.get("family")).and_then(Value::as_str);
    let font_style = p.get("fontStyle").and_then(Value::as_str);
    let same_family = family.is_some_and(|v| v == s.font_family);
    let named_before = s.postscript_name.clone();
    let mut font_matched_style = false;
    let mut style_matched_instance = false;
    if let Some(v) = family {
        if same_family && font_style.is_none() && p.get("weight").is_some() {
            carry_named_shape(s);
        }
        // An empty name stands for the default family.
        let previous = if s.font_family.is_empty() { photocraft_text::fonts::DEFAULT_FAMILY } else { &s.font_family };
        let other_family = !v.eq_ignore_ascii_case(previous);
        s.font_family = v.to_string();
        s.postscript_name = None;
        // Photoshop accepts either a family name or a face's PostScript name in the font field.
        // Resolve only exact PostScript matches here so an unknown family remains untouched.
        let mut text = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
        if !text.fonts.has_family(v) {
            let resolved = text.fonts.resolve_postscript(v);
            if resolved.exact {
                s.variations.retain(|f| f.axis != "wght");
                s.font_family = resolved.family;
                drop_shape_axes(s, &mut text.fonts);
                s.weight = resolved.weight;
                s.italic = resolved.italic;
                s.postscript_name = Some(v.to_string());
                let faces = text.fonts.faces(&s.font_family);
                // Check for a literal face before looking up variable instances so an exact static
                // face never borrows a variable sibling's derived instance axes.
                if let Some(face) = faces.iter().find(|f| f.postscript_name.as_deref() == Some(v)) {
                    if !face.axes.is_empty() {
                        s.variations.retain(|var| !face.axes.iter().any(|(tag, ..)| tag == &var.axis));
                    }
                } else if let Some(inst) = text.fonts.instance_by_postscript(&s.font_family, v) {
                    s.font_style = inst.style.clone();
                    font_matched_style = true;
                    sync_instance_variations(s, &faces, &inst);
                }
            }
        } else if other_family {
            // Another family's face has its own width and slant: the last one's do not follow.
            drop_shape_axes(s, &mut text.fonts);
        }
        hit(true);
    }
    if let Some(v) = font_style {
        s.font_style = v.to_string();
        s.postscript_name = None;
        // The style sets the weight, so a weight slider value set earlier stops overriding it
        // (`variations` in the same call apply after this).
        s.variations.retain(|f| f.axis != "wght");
        let l = v.to_lowercase();
        s.italic = l.contains("italic") || l.contains("oblique");
        let g = photocraft_text::fonts::guess_from_postscript(&format!("X-{}", v.replace(' ', "")));
        s.weight = g.weight;
        let mut text = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(face) = text.fonts.named_face(&s.font_family, v) {
            s.weight = face.weight.round() as u16;
            s.italic = face.italic;
            s.postscript_name = face.postscript_name;
            drop_shape_axes(s, &mut text.fonts);
            if !face.axes.is_empty() {
                s.variations.retain(|var| !face.axes.iter().any(|(tag, ..)| tag == &var.axis));
            }
        } else if let Some(inst) = text.fonts.named_style_instance(&s.font_family, v, s.italic) {
            // A named instance of a variable face: its own weight and axes, not a guess (#27104).
            // The style stays without the instance's PostScript name so automatic optical size
            // keeps following the type size; PSD export resolves the instance name via FontDb.
            s.weight = inst.weight.round() as u16;
            s.italic = inst.italic;
            style_matched_instance = true;
            drop_shape_axes(s, &mut text.fonts);
            let faces = text.fonts.faces(&s.font_family);
            sync_instance_variations(s, &faces, &inst);
        }
        hit(true);
    }
    if let Some(v) = p.get("weight").and_then(Value::as_f64) {
        let weight = v.clamp(1.0, 1000.0) as u16;
        if s.weight != weight {
            carry_named_shape(s);
            s.postscript_name = None;
            s.font_style.clear();
        }
        s.variations.retain(|f| f.axis != "wght");
        s.weight = weight;
        hit(true);
    }
    if let Some(v) = p.get("italic").and_then(Value::as_bool) {
        if s.italic != v {
            s.postscript_name = None;
            if !v {
                // Upright type has no slant left over from a slanted instance.
                s.variations.retain(|f| f.axis != "slnt");
            }
            // A style named in the same call keeps its label: the caller gave both the style and
            // its slant (a variable italic face's "Light" instance).
            if font_style.is_none() {
                s.font_style.clear();
            }
        }
        s.italic = v;
        hit(true);
    }
    if let Some(v) = p.get("postscriptName").and_then(Value::as_str) {
        // Another face chosen by its name, as above; a `fontStyle` in the same call did this.
        if font_style.is_none() && named_before.as_deref() != Some(v) {
            drop_shape_axes(s, &mut photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner()).fonts);
        }
        s.postscript_name = Some(v.to_string());
        hit(true);
    }
    // A font named by family (or a style that matched no face) has no PostScript name yet: fill in
    // the installed face's real name, so the PSD does not invent "<Family>-Regular" (#3556).
    if family.is_some() && font_style.is_none() {
        if s.postscript_name.is_some() {
            if !font_matched_style {
                s.font_style.clear();
            }
        } else if !(same_family && width_needs_variable_face(s)) {
            let mut text = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
            // Choose the new family's matching face or variable instance. Keep the old label only
            // when it describes that face, or states the requested weight and slant when no exact face matches.
            let matched = installed_postscript_for(&mut text.fonts, s, None, None);
            apply_family_face_identity(s, matched);
        }
    } else if font_key && s.postscript_name.is_none() && !style_matched_instance {
        let requested_style = (!s.font_style.is_empty()).then_some(s.font_style.as_str());
        if !width_needs_variable_face(s) {
            s.postscript_name = installed_postscript(s, requested_style);
        }
    }
    any
}

/// Keeps the width and slant of the face `s` names as axis values, before the name goes: the
/// variable face that may draw another weight has no other record of them (#27104).
fn carry_named_shape(s: &mut CharStyle) {
    let Some(ps) = &s.postscript_name else { return };
    let axes = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner()).fonts.named_shape_axes(&s.font_family, ps);
    for (axis, value) in axes {
        if !s.variations.iter().any(|f| f.axis == axis) {
            s.variations.push(FontVariation { axis, value });
        }
    }
}

/// Removes from `axes`, the `variations` object kept for new type, the `wdth` and `slnt` values
/// that the `font` or `fontStyle` of `props` replaces, as they are replaced on a layer whose family
/// is `family` (#27104).
pub fn drop_replaced_shape_axes(family: &str, props: &Value, axes: &mut serde_json::Map<String, Value>) {
    let shape = |axis: &str| matches!(axis, "wdth" | "slnt");
    let kept = |(axis, value): (&String, &Value)| {
        let value = value.as_f64().filter(|_| shape(axis))?;
        Some(FontVariation { axis: axis.clone(), value: value as f32 })
    };
    let variations: Vec<_> = axes.iter().filter_map(kept).collect();
    if variations.is_empty() {
        return;
    }
    let chosen: serde_json::Map<_, _> = ["font", "fontStyle"].iter().filter_map(|key| props.get(key).map(|v| ((*key).to_string(), v.clone()))).collect();
    let mut style = CharStyle { font_family: family.to_string(), variations, ..Default::default() };
    apply_font_props(&mut style, &Value::Object(chosen));
    axes.retain(|axis, value| {
        let replaced = |v: f64| !style.variations.iter().any(|f| f.axis == *axis && f.value == v as f32);
        !(shape(axis) && value.as_f64().is_some_and(replaced))
    });
}

/// Drops the `wdth` and `slnt` axis values for a face chosen by name, which has its own width and
/// slant as it has its own weight (#27104). A family without the axis ignores the value, so there
/// it stays as set.
fn drop_shape_axes(s: &mut CharStyle, fonts: &mut photocraft_text::FontDb) {
    let faces = fonts.faces(&s.font_family);
    let has = |axis: &str| faces.iter().any(|f| f.axes.iter().any(|(tag, ..)| tag == axis));
    s.variations.retain(|f| !(matches!(f.axis.as_str(), "wdth" | "slnt") && has(&f.axis)));
}

/// Whether `s` sets a width that only a variable face of its family has: naming the static face of
/// its weight would lose that width (#27104).
fn width_needs_variable_face(s: &CharStyle) -> bool {
    s.variations.iter().any(|f| f.axis == "wdth") && photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner()).fonts.needs_variable_face(s)
}

fn apply_family_face_identity(s: &mut CharStyle, matched: Option<(Option<String>, String)>) {
    if let Some((postscript_name, style)) = matched {
        if postscript_name.is_none() {
            // Without a PostScript name the actual subfamily is needed to distinguish
            // different faces with the same weight and slant.
            s.font_style = style;
        } else if !s.font_style.eq_ignore_ascii_case(&style) {
            s.font_style.clear();
        }
        s.postscript_name = postscript_name;
    } else if !s.font_style.is_empty() && !s.font_style.eq_ignore_ascii_case(&photocraft_text::fonts::fallback_style(f32::from(s.weight), s.italic)) {
        s.font_style.clear();
    }
}

#[cfg(test)]
fn keep_family_face(s: &mut CharStyle, face: Option<photocraft_text::fonts::FaceInfo>) {
    apply_family_face_identity(s, face.map(|f| (f.postscript_name, f.style)));
}

fn apply_char_values(s: &mut CharStyle, p: &Value) -> bool {
    let mut any = false;
    let mut hit = |b: bool| any |= b;
    if let Some(v) = f32p(p, "size") {
        s.size_pt = v.max(TYPE_STYLE_SIZE_MIN_PT);
        hit(true);
    }
    if let Some(c) = p.get("color").and_then(color) {
        s.color = c;
        hit(true);
    }
    if let Some(v) = f32p(p, "tracking") {
        s.tracking = v;
        hit(true);
    }
    // Divided before it is rounded to f32, so a style's share comes back as it was.
    if let Some(v) = p.get("tsume").and_then(Value::as_f64).filter(|v| v.is_finite()) {
        s.tsume = (v.clamp(0.0, 100.0) / 100.0) as f32;
        hit(true);
    }
    match p.get("leading") {
        Some(Value::Null) => {
            s.leading_pt = None;
            hit(true);
        }
        Some(Value::String(a)) if a == "auto" => {
            s.leading_pt = None;
            hit(true);
        }
        Some(v) if v.is_number() => {
            s.leading_pt = v.as_f64().map(|x| x as f32);
            hit(true);
        }
        _ => {}
    }
    if let Some(v) = f32p(p, "baselineShift") {
        s.baseline_shift_pt = v;
        hit(true);
    }
    if let Some(v) = f32p(p, "horizontalScale") {
        // A 0 % horizontal scale is kept: the glyphs vanish and the layer stays editable. A value
        // between 0 and 1 % is 1 %, as the reference application shows.
        s.horizontal_scale = if v > 0.0 { (v / 100.0).max(0.01) } else { 0.0 };
        hit(true);
    }
    if let Some(v) = f32p(p, "verticalScale") {
        // A 0 % vertical scale is ignored: the value stays as it was, with no state (#17962).
        if v > 0.0 {
            s.vertical_scale = (v / 100.0).max(0.01);
            hit(true);
        }
    }
    for (k, f) in [
        ("underline", &mut s.underline),
        ("strikethrough", &mut s.strikethrough),
        ("fauxBold", &mut s.faux_bold),
        ("fauxItalic", &mut s.faux_italic),
        ("ligatures", &mut s.ligatures),
        ("discretionaryLigatures", &mut s.discretionary_ligatures),
        // Vertical type: roman text turned along the column instead of upright (#16375).
        ("rotateRoman", &mut s.rotate_roman),
    ] {
        if let Some(v) = p.get(k).and_then(Value::as_bool) {
            *f = v;
            hit(true);
        }
    }
    match p.get("kerning") {
        // A number is Photoshop's manual kerning: no automatic pair kerning plus the value.
        Some(v) if v.is_number() => {
            if let Some(k) = v.as_f64().filter(|k| k.is_finite()) {
                s.kerning = Kerning::Off;
                s.kern = k.clamp(KERN_MIN, KERN_MAX) as f32;
                hit(true);
            }
        }
        Some(Value::String(v)) => {
            s.kerning = match v.to_ascii_lowercase().as_str() {
                "optical" => Kerning::Optical,
                "none" | "off" | "0" => Kerning::Off,
                _ => Kerning::Metrics,
            };
            s.kern = 0.0;
            hit(true);
        }
        _ => {}
    }
    if let Some(v) = p.get("caps").and_then(Value::as_str) {
        s.caps = match v {
            "small" | "smallCaps" => Caps::SmallCaps,
            "all" | "allCaps" => Caps::AllCaps,
            _ => Caps::Normal,
        };
        hit(true);
    }
    if let Some(v) = p.get("baseline").and_then(Value::as_str) {
        let baseline = match v {
            "superscript" => Some(FontBaseline::Superscript),
            "subscript" => Some(FontBaseline::Subscript),
            "normal" => Some(FontBaseline::Normal),
            _ => None,
        };
        // An unknown value keeps the style (the commands reject it in `check_size_tracking`).
        if let Some(b) = baseline {
            s.baseline = b;
            hit(true);
        }
    }
    any
}

fn apply_char_features(s: &mut CharStyle, p: &Value) -> bool {
    let mut any = false;
    let mut hit = |b: bool| any |= b;
    if let Some(Value::Object(m)) = p.get("features") {
        for (tag, v) in m {
            let value = v.as_u64().map(|x| x as u16).or_else(|| v.as_bool().map(u16::from)).unwrap_or(1);
            s.features.retain(|f| &f.tag != tag);
            s.features.push(FontFeature { tag: tag.clone(), value });
        }
        hit(true);
    }
    if let Some(m) = p.get("variations").and_then(Value::as_object) {
        if p.get("postscriptName").is_some() || m.is_empty() {
            merge_variations(s, m);
        } else {
            apply_variations(s, m);
        }
        hit(true);
    }
    if let Some(v) = p.get("language") {
        s.language = v.as_str().map(str::to_string);
        hit(true);
    }
    // An unknown value keeps the style (the commands reject it in `check_size_tracking`).
    if let Some(d) = p.get("digits").and_then(Value::as_str).and_then(digits_of) {
        s.digits = d;
        hit(true);
    }
    any
}

fn merge_variations(s: &mut CharStyle, edits: &serde_json::Map<String, Value>) {
    for (axis, v) in edits {
        s.variations.retain(|f| &f.axis != axis);
        if let Some(value) = v.as_f64().map(|x| x as f32).filter(|x| x.is_finite()) {
            s.variations.push(FontVariation { axis: axis.clone(), value });
        }
    }
}

fn apply_variations(s: &mut CharStyle, edits: &serde_json::Map<String, Value>) {
    let mut engine = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
    let fonts = &mut engine.fonts;
    let faces = fonts.faces(&s.font_family);
    let ps = s.postscript_name.as_deref();
    let literal_face_index = ps.and_then(|ps| faces.iter().position(|f| f.postscript_name.as_deref() == Some(ps)));
    let instance = if literal_face_index.is_some() { None } else { ps.and_then(|ps| fonts.instance_by_postscript(&s.font_family, ps)) };
    let style_instance = if ps.is_none() && !s.font_style.is_empty() { fonts.named_style_instance(&s.font_family, &s.font_style, s.italic) } else { None };
    if let Some(inst) = &instance
        && let Some(face) = faces.get(inst.face_index)
    {
        // A PSD may supply only the instance name. Keep its other axes when a slider moves.
        for (tag, _, default, _) in &face.axes {
            if !s.variations.iter().any(|v| &v.axis == tag)
                && let Some((_, value)) = inst.axes.iter().find(|(t, _)| t == tag)
                && !axis_matches(*value, *default)
            {
                s.variations.push(FontVariation { axis: tag.clone(), value: *value });
            }
        }
    }
    merge_variations(s, edits);
    let owner = if let Some(i) = literal_face_index {
        if !faces[i].axes.is_empty() {
            Some(i)
        } else if let Some((var_idx, keep_width)) = fonts.weight_axis_face_for(&s.font_family, s, s.italic, Some(i)) {
            if let Some(width) = keep_width
                && !s.variations.iter().any(|v| v.axis == "wdth")
            {
                s.variations.push(FontVariation { axis: "wdth".into(), value: width });
            }
            Some(var_idx)
        } else {
            None
        }
    } else if let Some(inst) = instance {
        Some(inst.face_index)
    } else if let Some(inst) = style_instance {
        Some(inst.face_index)
    } else {
        faces
            .iter()
            .enumerate()
            .filter(|(_, f)| f.axes.iter().any(|(tag, ..)| edits.contains_key(tag)))
            .min_by_key(|(_, f)| {
                (f.italic != s.italic, !s.variations.iter().all(|v| f.axes.iter().any(|(tag, ..)| tag == &v.axis)), !face_weight_matches(f, s))
            })
            .map(|(i, _)| i)
    };
    if let Some(index) = owner {
        if let Some(face) = faces.get(index) {
            let has_axis = |tag: &str| face.axes.iter().any(|(t, ..)| t == tag);
            let cleared = |tag: &str| edits.get(tag).is_some_and(|v| v.as_f64().is_none_or(|x| !(x as f32).is_finite()));
            let axis = |tag: &str| s.variations.iter().find(|v| v.axis == tag).map(|v| v.value);

            // Update CSS weight/slant only for axes the owning face supports, and restore the
            // owning face's baseline when an axis is explicitly cleared so materialization below
            // cannot recreate it.
            if let Some((_, min, default, max)) = face.axes.iter().find(|(t, ..)| t == "wght") {
                if let Some(w) = axis("wght") {
                    s.weight = w.round().clamp(1.0, 1000.0) as u16;
                } else if cleared("wght") {
                    let base = if min.is_finite() && max.is_finite() && min <= max { default.clamp(*min, *max) } else { face.weight };
                    s.weight = base.round().clamp(1.0, 1000.0) as u16;
                }
            }
            let ital_val = has_axis("ital").then(|| axis("ital")).flatten();
            let slnt_val = has_axis("slnt").then(|| axis("slnt")).flatten();
            if let Some(italic) = photocraft_text::fonts::variations_italic(ital_val, slnt_val) {
                s.italic = italic;
            } else if (has_axis("ital") && cleared("ital")) || (has_axis("slnt") && cleared("slnt")) {
                s.italic = face.italic;
            }

            // A real face name alone gives shaping its own CSS weight and slant. Materialize
            // non-default values as overrides if a previous command supplied only the CSS fields,
            // without recreating axes explicitly cleared by this edit.
            for (tag, min, default, max) in &face.axes {
                if !cleared(tag) && !s.variations.iter().any(|v| v.axis == *tag) {
                    let value = effective_axis_coord(s, tag, *min, *default, *max);
                    if !axis_matches(value, *default) {
                        s.variations.push(FontVariation { axis: tag.clone(), value });
                    }
                }
            }
        }
        let matched = installed_postscript_for(fonts, s, Some(index), None);
        (s.postscript_name, s.font_style) = matched.unwrap_or_default();
    }
}

/// Character fields that a copied run replaces exactly instead of merging with the caret's style.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PastedCharStyle {
    font_style: String,
    postscript_name: Option<String>,
    features: Vec<FontFeature>,
    variations: Vec<FontVariation>,
    rotate_roman: bool,
    style_sheet: Option<photocraft_doc::text_styles::CharacterStyleDef>,
}

impl PastedCharStyle {
    fn apply(&self, style: &mut CharStyle, destination_sheet: Option<u32>) {
        style.font_style.clone_from(&self.font_style);
        style.postscript_name.clone_from(&self.postscript_name);
        style.features.clone_from(&self.features);
        style.variations.clone_from(&self.variations);
        style.rotate_roman = self.rotate_roman;
        style.style_sheet = destination_sheet;
    }
}

const DIGIT_NAMES: &str =
    "asTyped, western, contextual, devanagari, bengali, gurmukhi, gujarati, odia, tamil, telugu, kannada, malayalam, arabicIndic, persian";

/// The digit style named `v` (the `digits` key of the type commands).
fn digits_of(v: &str) -> Option<Digits> {
    Some(match v {
        "asTyped" => Digits::AsTyped,
        "western" => Digits::Western,
        "contextual" => Digits::Contextual,
        "devanagari" => Digits::Devanagari,
        "bengali" => Digits::Bengali,
        "gurmukhi" => Digits::Gurmukhi,
        "gujarati" => Digits::Gujarati,
        "odia" => Digits::Odia,
        "tamil" => Digits::Tamil,
        "telugu" => Digits::Telugu,
        "kannada" => Digits::Kannada,
        "malayalam" => Digits::Malayalam,
        "arabicIndic" => Digits::ArabicIndic,
        "persian" => Digits::Persian,
        _ => return None,
    })
}

/// Keys of `type.setStyle` that pick targets or steer History, not a style.
const STYLE_META: [&str; 5] = ["layer", "layers", "range", "metricsAsShown", "coalesce"];

/// The History name of a `type.setStyle` call, as in the reference (#12048): only character keys
/// are Set Character Style, only paragraph keys Set Paragraph Style; a mix was not measured.
fn style_label(p: &Value) -> &'static str {
    let keys: Vec<&str> =
        p.as_object().map(|o| o.keys().map(String::as_str).filter(|k| !STYLE_META.contains(k) && !k.starts_with("__")).collect()).unwrap_or_default();
    let para = keys.iter().filter(|k| apply_para_props(&mut ParagraphStyle::default(), &json!({ **k: p[**k].clone() }))).count();
    match (para, keys.len() - para) {
        (0, 1..) => "Set Character Style",
        (1.., 0) => "Set Paragraph Style",
        _ => "Set Type Style",
    }
}

/// The `kinsoku` names of the type commands.
const KINSOKU_NAMES: [(&str, Kinsoku); 3] = [("none", Kinsoku::None), ("jisWeak", Kinsoku::JisWeak), ("jisMaximum", Kinsoku::JisMaximum)];
/// The `mojikumi` names of the type commands.
const MOJIKUMI_NAMES: [(&str, Mojikumi); 5] =
    [("none", Mojikumi::None), ("set1", Mojikumi::Set1), ("set2", Mojikumi::Set2), ("set3", Mojikumi::Set3), ("set4", Mojikumi::Set4)];

/// The setting that the paragraph key `key` of `p` names in `names`, in any letter case, as `type.info` reports a
/// listed one in another; `None` without the key or for null, an error for another value.
fn named_setting<T: Clone>(p: &Value, key: &str, names: &[(&str, T)]) -> std::result::Result<Option<T>, String> {
    let Some(v) = p.get(key).filter(|v| !v.is_null()) else { return Ok(None) };
    match names.iter().find(|(name, _)| v.as_str().is_some_and(|v| v.eq_ignore_ascii_case(name))) {
        Some((_, setting)) => Ok(Some(setting.clone())),
        None => Err(format!("{key} must be one of {}", names.iter().map(|(name, _)| *name).collect::<Vec<_>>().join(", "))),
    }
}

/// Validates the `kinsoku` and `mojikumi` keys, so a typo is an error rather than no change.
fn check_kinsoku_mojikumi(p: &Value) -> std::result::Result<(), String> {
    named_setting(p, "kinsoku", &KINSOKU_NAMES)?;
    named_setting(p, "mojikumi", &MOJIKUMI_NAMES).map(|_| ())
}

/// Whether the paragraph keys of the `type.setStyle` call `p` are only ones the layout does not follow, and it has no
/// character key, so that the layer's pixels stay as they are.
fn keeps_pixels(p: &Value) -> bool {
    let keys = p.as_object().map(|o| o.keys().map(String::as_str)).into_iter().flatten().filter(|k| !STYLE_META.contains(k) && !k.starts_with("__"));
    let mut keys = keys.peekable();
    keys.peek().is_some() && keys.all(|k| matches!(k, "kinsoku" | "mojikumi"))
}

/// Whether the `type.edit` call `p` only picks a kinsoku or mojikumi set: an empty replacement at one place, with
/// `paragraph` keys the layout does not follow, and nothing else that changes the text or its layout.
fn edit_keeps_pixels(p: &Value) -> bool {
    let only_known =
        p.as_object().is_some_and(|o| o.keys().all(|k| matches!(k.as_str(), "layer" | "replace" | "paragraph" | "coalesce") || k.starts_with("__")));
    let empty_replace = p.get("replace").is_some_and(|r| {
        let (start, end) = (r.get("start").and_then(Value::as_u64).unwrap_or(0), r.get("end").and_then(Value::as_u64));
        end == Some(start) && r.get("text").and_then(Value::as_str).is_none_or(str::is_empty)
    });
    only_known && empty_replace && p.get("paragraph").is_some_and(keeps_pixels)
}

/// Adds to the result `out` that a kinsoku or mojikumi set chosen by `p` is stored but not laid out yet.
pub fn warn_kinsoku_mojikumi(p: &Value, out: &mut Value) {
    // A name, or a model form such as `{"Other": "name"}`: any value but null and "none" chooses a set.
    let chosen = |key: &str| match p.get(key) {
        None | Some(Value::Null) => false,
        Some(Value::String(name)) => !name.eq_ignore_ascii_case("none"),
        Some(_) => true,
    };
    if !chosen("kinsoku") && !chosen("mojikumi") {
        return;
    }
    let note = json!("kinsoku and mojikumi are kept with the text and saved, but do not change its line breaks or spacing yet");
    match out.get_mut("warnings").and_then(Value::as_array_mut) {
        Some(warnings) => warnings.push(note),
        None => out["warnings"] = json!([note]),
    }
}

/// Applies paragraph-style keys from JSON. Returns true if any key was present.
pub fn apply_para_props(s: &mut ParagraphStyle, p: &Value) -> bool {
    let mut any = false;
    if let Some(v) = p.get("align").and_then(Value::as_str) {
        s.align = match v {
            "center" => TextAlign::Center,
            "right" => TextAlign::Right,
            "justify" | "justifyLeft" => TextAlign::JustifyLeft,
            "justifyCenter" => TextAlign::JustifyCenter,
            "justifyRight" => TextAlign::JustifyRight,
            "justifyAll" => TextAlign::JustifyAll,
            _ => TextAlign::Left,
        };
        any = true;
    }
    for (k, f) in [
        ("firstLineIndent", &mut s.first_line_indent_pt),
        ("startIndent", &mut s.start_indent_pt),
        ("endIndent", &mut s.end_indent_pt),
        ("spaceBefore", &mut s.space_before_pt),
        ("spaceAfter", &mut s.space_after_pt),
        ("autoLeading", &mut s.auto_leading),
    ] {
        if let Some(v) = f32p(p, k) {
            *f = if k == "autoLeading" { v / 100.0 } else { v };
            any = true;
        }
    }
    if let Some(v) = p.get("direction").and_then(Value::as_str) {
        s.direction = match v {
            "ltr" => TextDirection::Ltr,
            "rtl" => TextDirection::Rtl,
            _ => TextDirection::Auto,
        };
        any = true;
    }
    if let Some(v) = p.get("hyphenate").and_then(Value::as_bool) {
        s.hyphenate = v;
        any = true;
    }
    if let Some(v) = p.get("hangingPunctuation").and_then(Value::as_bool) {
        s.hanging_punctuation = v;
        any = true;
    }
    for ((key, limits), field) in SPACING_KEYS.into_iter().zip([&mut s.word_spacing, &mut s.letter_spacing, &mut s.glyph_scaling]) {
        if let Some(Ok(range)) = p.get(key).map(|v| spacing_range(key, v, limits)) {
            *field = range;
            any = true;
        }
    }
    let counts = [&mut s.hyphenate_word_size, &mut s.hyphenate_after_first, &mut s.hyphenate_before_last, &mut s.hyphenate_limit];
    for ((key, min, max), field) in HYPHENATION_COUNTS.into_iter().zip(counts) {
        if let Some(n) = p.get(key).and_then(|v| count_in(v, min, max)) {
            *field = n;
            any = true;
        }
    }
    if let Some(zone) = p.get("hyphenationZone").and_then(Value::as_f64).filter(|z| (0.0..=HYPHENATION_ZONE_MAX).contains(z)) {
        s.hyphenation_zone = zone as f32;
        any = true;
    }
    if let Some(v) = p.get("hyphenateCapitalized").and_then(Value::as_bool) {
        s.hyphenate_capitalized = v;
        any = true;
    }
    if let Some(Ok(list)) = p.get("list").map(list_of) {
        s.list = list;
        any = true;
    }
    if let Ok(Some(kinsoku)) = named_setting(p, "kinsoku", &KINSOKU_NAMES) {
        s.kinsoku = kinsoku;
        any = true;
    }
    if let Ok(Some(mojikumi)) = named_setting(p, "mojikumi", &MOJIKUMI_NAMES) {
        s.mojikumi = mojikumi;
        any = true;
    }
    any
}

/// Characters that end a line (Unicode's mandatory breaks, and the ETX paragraph text uses): a
/// list marker or suffix with one would put the marker on a line of its own.
const LINE_BREAKS: [char; 8] = ['\r', '\n', '\u{3}', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}'];

const NUMBERING_NAMES: &str = "decimal, lowerAlpha, upperAlpha, lowerRoman, upperRoman";

/// The list style the `list` key names (#6725): `"none"` or null (no list), `"bullet"`,
/// `"numbered"`, or an object with `"bullet":marker` or `"numbering":name`, and `"suffix"`
/// (after each number, default "."), `"start"` (default 1) and `"tier"` (default 0).
fn list_of(v: &Value) -> std::result::Result<Option<ListStyle>, String> {
    const KEYS: &str = "list must be \"none\", \"bullet\", \"numbered\" or an object with \"bullet\" or \"numbering\"";
    let object = match v {
        Value::Null => return Ok(None),
        Value::String(name) => {
            return match name.as_str() {
                "none" => Ok(None),
                "bullet" => Ok(Some(ListStyle::default())),
                "numbered" => Ok(Some(ListStyle::numbered(Numbering::Decimal, "."))),
                _ => Err(KEYS.into()),
            };
        }
        Value::Object(object) => object,
        _ => return Err(KEYS.into()),
    };
    if let Some(unknown) = object.keys().find(|k| !matches!(k.as_str(), "bullet" | "numbering" | "suffix" | "start" | "tier")) {
        return Err(format!("unknown list key \"{unknown}\": use bullet, numbering, suffix, start or tier"));
    }
    if object.contains_key("suffix") && !object.contains_key("numbering") {
        return Err("list suffix goes with \"numbering\", not \"bullet\"".into());
    }
    let count = |key: &str| match object.get(key) {
        None => Ok(None),
        Some(n) => n.as_u64().and_then(|n| u32::try_from(n).ok()).map(Some).ok_or_else(|| format!("list {key} must be a whole number from 0")),
    };
    let mut list = match (object.get("bullet"), object.get("numbering")) {
        (Some(Value::String(marker)), None) => ListStyle::bullet(marker),
        (Some(_), None) => return Err(BULLET_TEXT.into()),
        (None, Some(Value::String(name))) => {
            let numbering = match name.as_str() {
                "decimal" => Numbering::Decimal,
                "lowerAlpha" => Numbering::LowerAlpha,
                "upperAlpha" => Numbering::UpperAlpha,
                "lowerRoman" => Numbering::LowerRoman,
                "upperRoman" => Numbering::UpperRoman,
                _ => return Err(format!("list numbering must be one of {NUMBERING_NAMES}")),
            };
            let suffix = match object.get("suffix") {
                None => ".",
                Some(Value::String(suffix)) => suffix.as_str(),
                Some(_) => return Err(SUFFIX_TEXT.into()),
            };
            ListStyle::numbered(numbering, suffix)
        }
        (None, Some(_)) => return Err(format!("list numbering must be one of {NUMBERING_NAMES}")),
        _ => return Err(KEYS.into()),
    };
    if let Some(start) = count("start")? {
        list.start = start;
    }
    if let Some(tier) = count("tier")? {
        list.tier = tier;
    }
    check_list_marker(&list)?;
    Ok(Some(list))
}

const BULLET_ONE_LINE: &str = "list bullet must be a marker of one line";
const SUFFIX_ONE_LINE: &str = "list suffix must be text of one line";
const BULLET_TEXT: &str = "list bullet must be text";
const SUFFIX_TEXT: &str = "list suffix must be text";
const BULLET_CONTROL: &str = "list bullet must not contain control characters";
const SUFFIX_CONTROL: &str = "list suffix must not contain control characters";

/// Refuses a list style whose bullet is empty or whose bullet or number suffix has a line break or
/// another control character (a tab, NUL, ESC: the shaper would draw it as a glyph),
/// whichever form it came in: the `list` key of `type.setStyle` or a model-form `ListStyle`.
pub fn check_list_marker(list: &ListStyle) -> std::result::Result<(), String> {
    match &list.marker {
        ListMarker::Bullet { marker } if marker.is_empty() || marker.contains(LINE_BREAKS) => Err(BULLET_ONE_LINE.into()),
        ListMarker::Bullet { marker } if marker.contains(char::is_control) => Err(BULLET_CONTROL.into()),
        ListMarker::Numbered { suffix, .. } if suffix.contains(LINE_BREAKS) => Err(SUFFIX_ONE_LINE.into()),
        ListMarker::Numbered { suffix, .. } if suffix.contains(char::is_control) => Err(SUFFIX_CONTROL.into()),
        _ => Ok(()),
    }
}

/// Validates the `list` key, so a typo is an error rather than no change.
pub fn check_list(p: &Value) -> std::result::Result<(), String> {
    p.get("list").map_or(Ok(()), |v| list_of(v).map(|_| ()))
}

fn push_merge<S: PartialEq>(out: &mut Vec<(usize, S)>, len: usize, st: S) {
    if len == 0 {
        return;
    }
    match out.last_mut() {
        Some(last) if last.1 == st => last.0 += len,
        _ => out.push((len, st)),
    }
}

/// Applies `f` to the character style of bytes `a..b` (splitting runs at the edges).
pub fn style_range(t: &mut TextLayer, a: usize, b: usize, f: &dyn Fn(&mut CharStyle)) {
    // A reversed range styles nothing; `b < a` would underflow the styled run's length (#714).
    let b = b.max(a);
    let runs = t.char_runs();
    if t.text.is_empty() {
        let mut st = runs.into_iter().next().map(|r| r.style).unwrap_or_default();
        f(&mut st);
        t.runs = vec![TextRun { len: 0, style: st }];
        t.sync_summary();
        return;
    }
    let mut out: Vec<(usize, CharStyle)> = Vec::new();
    let mut at = 0;
    for r in runs {
        let (rs, re) = (at, at + r.len);
        at = re;
        let (ca, cb) = (a.clamp(rs, re), b.clamp(rs, re));
        push_merge(&mut out, ca - rs, r.style.clone());
        let mut st = r.style.clone();
        f(&mut st);
        push_merge(&mut out, cb - ca, st);
        push_merge(&mut out, re - cb, r.style);
    }
    t.runs = out.into_iter().map(|(len, style)| TextRun { len, style }).collect();
    t.sync_summary();
}

/// The style of the paragraph at byte `at`: the last paragraph run starting at or before it.
pub fn paragraph_style_at(t: &TextLayer, at: usize) -> ParagraphStyle {
    let mut start = 0usize;
    let mut style = ParagraphStyle::default();
    for r in t.paragraph_runs() {
        if start > at {
            break;
        }
        style = r.style;
        start = start.saturating_add(r.len);
    }
    style
}

/// The style the paragraph holding byte `at` is shown with: the style at the paragraph's start, whichever of its runs
/// holds `at` (a paragraph made by deleting a line break keeps both runs). A byte past every paragraph reads at itself.
pub fn shown_paragraph_style_at(t: &TextLayer, at: usize) -> ParagraphStyle {
    let start = photocraft_text::layout::split_paragraphs(&t.text).into_iter().find(|pr| pr.start <= at && at < pr.end).map_or(at, |pr| pr.start);
    paragraph_style_at(t, start)
}

/// Whether the paragraph at bytes `start..end` of `text` is one a paragraph change to bytes `a..b` touches. The whole text
/// reaches the empty paragraph after a trailing line break too, which has no bytes for a range to cover: a layer styled as
/// a whole is styled in every paragraph (#26175).
fn paragraph_touched(text: &str, start: usize, end: usize, a: usize, b: usize) -> bool {
    let whole = a == 0 && b == text.len() && b > 0;
    let trailing_break = text.ends_with(['\r', '\n']);
    whole || (start < b && end > a) || (a == b && a >= start && (a < end || start == end || (end == text.len() && !trailing_break)))
}

/// The paragraph styles that a paragraph change to bytes `a..b` of `t` (`style_paragraphs`) changes: every run of each
/// paragraph it touches, so a paragraph with runs of different styles shows them all, not only the ones inside `a..b`.
pub fn touched_paragraph_styles(t: &TextLayer, a: usize, b: usize) -> Vec<ParagraphStyle> {
    let runs = t.paragraph_runs();
    let mut starts = Vec::with_capacity(runs.len());
    let mut at = 0usize;
    for r in &runs {
        starts.push(at);
        at = at.saturating_add(r.len);
    }
    let mut out = Vec::new();
    // Paragraphs and runs both come in text order, so the first run that reaches past a paragraph's start only moves on: one
    // pass over the runs for all the paragraphs, not one per paragraph.
    let mut first = 0usize;
    for pr in photocraft_text::layout::split_paragraphs(&t.text) {
        while let Some((r, s)) = runs.get(first).zip(starts.get(first)) {
            if s.saturating_add(r.len) > pr.start {
                break;
            }
            first += 1;
        }
        if !paragraph_touched(&t.text, pr.start, pr.end, a, b) {
            continue;
        }
        let inside: Vec<_> = if pr.start < pr.end {
            let from = first.min(runs.len());
            runs[from..]
                .iter()
                .zip(&starts[from..])
                .take_while(|(_, s)| **s < pr.end)
                .filter(|(r, s)| s.saturating_add(r.len) > pr.start)
                .map(|(r, _)| r)
                .collect()
        } else {
            Vec::new()
        };
        match inside.as_slice() {
            [] => out.extend(starts.partition_point(|&s| s <= pr.start).checked_sub(1).or(Some(0)).and_then(|i| runs.get(i)).map(|r| r.style.clone())),
            found => out.extend(found.iter().map(|r| r.style.clone())),
        }
    }
    out
}

/// Applies `f` to every paragraph touching bytes `a..b` (paragraph runs follow paragraphs). `f` is applied to every
/// run of a touched paragraph, so each run keeps the fields `f` leaves alone; the other paragraphs keep their runs.
pub fn style_paragraphs(t: &mut TextLayer, a: usize, b: usize, f: &dyn Fn(&mut ParagraphStyle)) {
    let old = t.paragraph_runs();
    let starts: Vec<usize> = old
        .iter()
        .scan(0, |acc, r| {
            let s = *acc;
            *acc += r.len;
            Some(s)
        })
        .collect();
    let style_at = |off: usize| old[starts.iter().rposition(|&s| s <= off).unwrap_or(0)].style.clone();
    let mut out: Vec<(usize, ParagraphStyle)> = Vec::new();
    let trailing_break = t.text.ends_with(['\r', '\n']);
    for pr in photocraft_text::layout::split_paragraphs(&t.text) {
        let mut st = style_at(pr.start);
        let terminal_empty = pr.start == pr.end;
        let touches = paragraph_touched(&t.text, pr.start, pr.end, a, b);
        if !terminal_empty {
            // Each run of the paragraph keeps its own fields: `f` is applied to every run of a touched paragraph, and an
            // untouched paragraph keeps the runs it has, also when they differ inside it.
            let mut kept = false;
            for (r, s) in old.iter().zip(&starts) {
                let (from, to) = ((*s).max(pr.start), (s + r.len).min(pr.end));
                if from < to {
                    let mut run = r.style.clone();
                    if touches {
                        f(&mut run);
                    }
                    push_merge(&mut out, to - from, run);
                    kept = true;
                }
            }
            if kept {
                continue;
            }
        }
        if touches {
            f(&mut st);
        }
        if terminal_empty && trailing_break {
            // This paragraph has no bytes but must retain its own style for the
            // next typed character and for the PSD's final paragraph marker.
            out.push((0, st));
        } else {
            push_merge(&mut out, pr.len(), st.clone());
            if out.is_empty() {
                out.push((0, st));
            }
        }
    }
    t.paragraphs = out.into_iter().map(|(len, style)| ParagraphRun { len, style }).collect();
}

/// Replaces bytes `a..b` with `new`, keeping styles: replacing a selection keeps the style of its
/// first character (as Photoshop does, so retyping a smaller second line stays small); inserting
/// at a caret takes the style of the character before it (or after it at the start).
/// The part of `old` that differs from `new`: its byte range in `old` and the text that replaces
/// it, after the longest common prefix and then the longest common suffix that doesn't overlap it
/// (both on character boundaries).
fn changed_span<'a>(old: &str, new: &'a str) -> (usize, usize, &'a str) {
    let prefix = old.char_indices().zip(new.chars()).find(|((_, a), b)| a != b).map_or_else(|| old.len().min(new.len()), |((i, _), _)| i);
    let (old_rest, new_rest) = (&old[prefix..], &new[prefix..]);
    let suffix: usize = old_rest.chars().rev().zip(new_rest.chars().rev()).take_while(|(a, b)| a == b).map(|(a, _)| a.len_utf8()).sum();
    (prefix, old.len() - suffix, &new[prefix..new.len() - suffix])
}

pub fn replace_text(t: &mut TextLayer, a: usize, b: usize, new: &str) {
    fn adjust<S: Clone + PartialEq>(runs: Vec<(usize, S)>, a: usize, b: usize, ins: usize, trailing_paragraph: bool) -> Vec<(usize, S)> {
        let mut out: Vec<(usize, S)> = Vec::new();
        let mut at = 0;
        // Paragraph runs only: the non-empty paragraph that starts exactly at an insertion point.
        let starts_here = || {
            let mut s = 0;
            runs.iter().position(|r| {
                let here = s == a && r.0 > 0;
                s += r.0;
                here
            })
        };
        let host = if trailing_paragraph && a == b && runs.last().is_some_and(|r| r.0 == 0) && a == runs.iter().map(|r| r.0).sum::<usize>() {
            // Inserted text belongs to a styled final empty paragraph, not to
            // the preceding paragraph whose break ends at this byte offset.
            runs.len() - 1
        } else if let Some(next) = (trailing_paragraph && a == b && a > 0).then(starts_here).flatten() {
            // Text inserted at the start of a paragraph belongs to that paragraph, not to the one
            // whose break ends there (#8489).
            next
        } else {
            runs.iter()
                .scan(0, |acc, r| {
                    let s = *acc;
                    *acc += r.0;
                    Some((s, s + r.0))
                })
                .position(|(s, e)| {
                    if a == 0 {
                        e > 0 || s == 0
                    } else if a < b {
                        a >= s && a < e
                    } else {
                        a > s && a <= e
                    }
                })
                .unwrap_or(0)
        };
        for (i, (len, st)) in runs.into_iter().enumerate() {
            let (rs, re) = (at, at + len);
            at = re;
            let keep = (a.clamp(rs, re) - rs) + (re - b.clamp(rs, re));
            let add = if i == host { ins } else { 0 };
            push_merge(&mut out, keep + add, st);
        }
        out
    }
    let (a, b) = (a.min(t.text.len()), b.min(t.text.len()).max(a.min(t.text.len())));
    let new = norm_text(new);
    let cr: Vec<(usize, CharStyle)> = t.char_runs().into_iter().map(|r| (r.len, r.style)).collect();
    let pr: Vec<(usize, ParagraphStyle)> = t.paragraph_runs().into_iter().map(|r| (r.len, r.style)).collect();
    let first_c = cr.first().map(|r| r.1.clone()).unwrap_or_default();
    let first_p = pr.first().map(|r| r.1.clone()).unwrap_or_default();
    let trailing_style = t.text.ends_with(['\r', '\n']).then(|| pr.last().filter(|r| r.0 == 0).map(|r| r.1.clone())).flatten();
    let mut cr = adjust(cr, a, b, new.len(), false);
    let mut pr = adjust(pr, a, b, new.len(), true);
    t.text.replace_range(a..b, &new);
    if t.text.ends_with(['\r', '\n'])
        && let Some(style) = trailing_style
    {
        pr.push((0, style));
    }
    if cr.is_empty() {
        cr.push((t.text.len(), first_c));
    }
    if pr.is_empty() {
        pr.push((t.text.len(), first_p));
    }
    t.runs = cr.into_iter().map(|(len, style)| TextRun { len, style }).collect();
    t.paragraphs = pr.into_iter().map(|(len, style)| ParagraphRun { len, style }).collect();
    t.sync_summary();
}

/// Re-renders the layer's pixels and regenerates its PSD `TySh` data.
pub fn refresh(doc: &Document, t: &mut TextLayer) {
    refresh_at(doc.resolution_dpi, doc.pixel_format(), t);
}

/// [`refresh`] given only the two things it reads from the document: its resolution and its
/// pixel format. A caller holding the layer mutably reads them first instead of cloning the whole
/// document to pass it, once per keystroke and pointer move while typing (#7092).
pub fn refresh_at(dpi: f32, format: PixelFormat, t: &mut TextLayer) {
    let (layout, rendered) = {
        let mut eng = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
        eng.render(t, dpi, format)
    };
    store_render(t, dpi, layout, rendered);
}

/// Refreshes a transform's fallback text without replacing its cache on a rendering error.
pub(crate) fn refresh_checked(doc: &Document, t: &mut TextLayer) -> std::result::Result<(), Rect> {
    refresh_checked_at(doc.resolution_dpi, doc.pixel_format(), t)
}

/// [`refresh_at`] without replacing the cache on a rendering error, which is the refused ink rectangle.
pub(crate) fn refresh_checked_at(dpi: f32, format: PixelFormat, t: &mut TextLayer) -> std::result::Result<(), Rect> {
    let (layout, rendered) = {
        let mut eng = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
        eng.render_checked(t, dpi, format)?
    };
    store_render(t, dpi, layout, rendered);
    Ok(())
}

/// [`refresh_at`] after an edit the layout does not follow: the pixels stay, also a file's own for a missing font, and so do
/// the bounds in the PSD type data, which is written anew. A layer without
/// pixels is drawn, and one without such data gets it from a layout.
pub fn refresh_undrawn(dpi: f32, format: PixelFormat, t: &mut TextLayer) {
    photocraft_text::psd::restore_dynamic_text(t);
    match photocraft_text::psd::rebuild_tysh(t, dpi).filter(|_| t.cache.is_some()) {
        Some(raw) => t.psd_raw = Some(Arc::new(raw)),
        None => {
            let pixels = (t.cache.clone(), t.cache_from_file);
            refresh_at(dpi, format, t);
            if pixels.0.is_some() {
                (t.cache, t.cache_from_file) = pixels;
            }
        }
    }
}

fn store_render(t: &mut TextLayer, dpi: f32, layout: photocraft_text::TextLayout, rendered: photocraft_text::Rendered) {
    t.cache = Some(rendered.surface);
    t.cache_from_file = Some(false);
    photocraft_text::psd::restore_dynamic_text(t);
    t.psd_raw = photocraft_text::psd::build_tysh(t, dpi, layout.bounds()).map(Arc::new);
}

/// Makes `t` paragraph text in the box `[x, y, width, height]`: the box sits at the text-space
/// origin and the layer transform moves it to `(x, y)`, keeping its linear part. `x` and `y` are
/// document px (the transform's translation); `width` and `height` are text-space px, so under a
/// scaled transform they are scaled by its linear part.
/// `type.edit`'s `box` param and the Type tool's live box-drag preview both use it, so the preview
/// shows exactly the layer the command would make. Non-finite numbers count as 0, as a JSON
/// `null` does in the command (a width or height of 0 becomes the 1 px minimum). The stored size
/// is clamped to `1.0..=f32::MAX` so a huge input can't become an infinite `f32`.
pub fn apply_box(t: &mut TextLayer, b: [f64; 4]) {
    let [x, y, w, h] = b.map(|v| if v.is_finite() { v } else { 0.0 });
    let size = |v: f64| v.clamp(1.0, f64::from(f32::MAX)) as f32;
    let lin = t.transform.m;
    t.shape = TextShape::Box { x: 0.0, y: 0.0, width: size(w), height: size(h) };
    t.transform = Affine { m: [lin[0], lin[1], lin[2], lin[3], x, y] };
}

/// [`refresh`] without the re-render: the pixels stay as they are, and so does a saved type
/// record, which the transform already moved (`transform_cmds::apply_transform`) and which keeps
/// its boxes, measured with the real font. Only a layer without one gets a record, built from `t`.
pub(crate) fn refresh_record(doc: &Document, t: &mut TextLayer) {
    if t.psd_raw.is_some() {
        return;
    }
    let dpi = doc.resolution_dpi;
    let bounds = {
        let mut eng = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
        eng.layout(t, dpi).bounds()
    };
    t.psd_raw = photocraft_text::psd::build_tysh(t, dpi, bounds).map(Arc::new);
}

/// Refuses to change a type layer under Lock All (its own or an enclosing group's), with
/// Photoshop's message. Every command that edits a type layer's text calls it first (#3132, #4188).
pub(crate) fn check_text_unlocked(doc: &Document, id: LayerId) -> Result<()> {
    let layer = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    if doc.effective_locks(id).all {
        return Err(EngineError::Other(format!("Could not complete your request because the layer \"{}\" is locked", layer.name)));
    }
    Ok(())
}

/// Runs `f` on a type layer as one undo step. `f` may set an explicit layer name (`type.edit`'s
/// `name`), which is applied in the same step; otherwise an auto-named layer follows its text.
/// `f` gets the document's resolution (dpi).
fn with_text_layer<R>(s: &mut Session, p: &Value, label: &str, f: impl FnOnce(&mut TextLayer, f32, &mut Option<String>) -> Result<R>) -> Result<R> {
    with_text_layer_keeping(s, p, label, false, f)
}

/// [`with_text_layer`]; with `keep_pixels` the layer's pixels stay as they are ([`refresh_undrawn`]) instead of being drawn again.
fn with_text_layer_keeping<R>(
    s: &mut Session,
    p: &Value,
    label: &str,
    keep_pixels: bool,
    f: impl FnOnce(&mut TextLayer, f32, &mut Option<String>) -> Result<R>,
) -> Result<R> {
    let id = layer_id(s, p)?;
    check_text_unlocked(&s.active().ok_or(EngineError::NoDocument)?.doc, id)?;
    let typed = typed_name(s, id);
    // The Type tool's provisional "Layer N" stays until the commit names the layer, even when the
    // text reads "Layer 1" for a moment (#12047).
    let provisional = s.active().is_some_and(|d| d.provisional_names.contains(&id));
    let given = s.active().and_then(|d| d.provisional_given.get(&id)).cloned();
    let mut named = None;
    let mut followed = false;
    let (r, damage) = s.edit(label, |doc, _| {
        let (dpi, format) = (doc.resolution_dpi, doc.pixel_format());
        let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
        let auto_named = !provisional && (is_auto_named(l, typed.as_deref()) || is_restored_provisional(l, given.as_deref(), typed.as_deref()));
        let LayerContent::Text(t) = &mut l.content else {
            return Err(EngineError::Other(format!("layer {} is {} {} layer, not a type layer", id.0, l.content.article(), l.content.kind_name())));
        };
        let before = t.cache.as_ref().map(|c| c.tile_bounds());
        // Only a text change renames: a style or layout edit keeps a copy's "Title copy" (#9023).
        let old_text = auto_named.then(|| t.text.clone());
        followed = auto_named;
        let mut rename = None;
        let r = f(t, dpi, &mut rename)?;
        if keep_pixels {
            refresh_undrawn(dpi, format, t);
        } else {
            refresh_at(dpi, format, t);
        }
        // Only this layer's pixels changed: the canvas recomposites their old and new area
        // instead of the whole document (#124). Unknown old pixels mean a full refresh.
        let damage = before.zip(t.cache.as_ref().map(|c| c.tile_bounds())).map(|(a, b)| a.union(&b));
        named.clone_from(&rename);
        let name = rename.or_else(|| old_text.is_some_and(|old| old != t.text).then(|| layer_name(&t.text)));
        if let Some(n) = name {
            l.name = n;
        }
        Ok((r, damage))
    })?;
    forget_typed_name(s, id, followed);
    if let Some(n) = named {
        // The Type tool's commit names its provisional layer after the text (#12047): that name is
        // the text's, not one the user typed, so the layer keeps following its text.
        // Its "Layer N" for a layer left without text (#33088) is not the user's either.
        if !provisional && p.get("provisionalName").and_then(Value::as_bool) != Some(true) {
            note_typed_name(s, id, &n);
        }
        if let Some(d) = s.active_mut() {
            d.provisional_names.remove(&id);
        }
    }
    if let Some(d) = damage {
        s.hint_damage(d);
    }
    Ok(r)
}

/// The names a command that turns type layers `ids` into another kind of layer gives them: a layer still under the
/// Type tool's provisional "Layer N" takes its text's name, as the commit it no longer gets would have named it
/// (#12047). Other layers, one the user renamed and one without text are left out.
pub(crate) fn names_before_convert(s: &Session, ids: &[LayerId]) -> Vec<(LayerId, String)> {
    let Some(d) = s.active() else { return Vec::new() };
    ids.iter()
        .filter(|id| d.provisional_names.contains(id))
        .filter_map(|&id| {
            let l = d.doc.layer(id)?;
            let LayerContent::Text(t) = &l.content else { return None };
            let given = d.provisional_given.get(&id).map(String::as_str);
            let named = is_restored_provisional(l, given, d.typed_names.get(&id).map(String::as_str)) && !t.text.trim().is_empty();
            named.then(|| (id, layer_name(&t.text)))
        })
        .collect()
}

/// After a convert gave layers their [`names_before_convert`]: their first edit is over, so when Undo brings the type
/// layer back under its provisional name, it follows its text.
pub(crate) fn end_provisional_names(s: &mut Session, names: &[(LayerId, String)]) {
    if let Some(d) = s.active_mut() {
        for (id, _) in names {
            d.provisional_names.remove(id);
        }
    }
}

/// Turns type layers into pixel layers as one history step.
pub(crate) fn rasterize_type_layers(s: &mut Session, ids: &[LayerId]) -> Result<()> {
    let names = names_before_convert(s, ids);
    s.edit("Rasterize Type", |doc, _| {
        let (dpi, format) = (doc.resolution_dpi, doc.pixel_format());
        for &id in ids {
            let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
            let LayerContent::Text(t) = &mut l.content else {
                return Err(EngineError::Other(format!("layer {} is not a type layer", id.0)));
            };
            if t.cache.is_none() {
                refresh_at(dpi, format, t);
            }
            let surface = t.cache.take().unwrap_or_else(|| photocraft_raster::Surface::new(format));
            let surface = if surface.format() == format { surface } else { surface.convert(format) };
            l.content = LayerContent::Raster(surface);
            l.psd_blocks.retain(|(k, _)| k != b"TySh");
        }
        for (id, name) in &names {
            doc.layer_mut(*id).ok_or(EngineError::NoLayer(*id))?.name.clone_from(name);
        }
        Ok(())
    })?;
    end_provisional_names(s, &names);
    Ok(())
}

/// Direct formatting follows the selected Type layers, while an explicit layer or character
/// range keeps its single-layer scope. Selected groups are not expanded.
pub(crate) fn format_targets(s: &Session, p: &Value) -> Result<Vec<LayerId>> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let single = p.get("layer").is_some() || (p.get("range").is_some() && p.get("layers").is_none());
    let ids = if single {
        vec![layer_id(s, p)?]
    } else if let Some(value) = p.get("layers") {
        value
            .as_array()
            .ok_or_else(|| EngineError::Other("layers must be an array of layer IDs".into()))?
            .iter()
            .map(|v| v.as_u64().map(LayerId).ok_or_else(|| EngineError::Other("layers must contain layer IDs".into())))
            .collect::<Result<Vec<_>>>()?
    } else {
        st.selected_layers().to_vec()
    };
    let mut targets = Vec::new();
    for id in ids {
        let l = st.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
        if matches!(l.content, LayerContent::Text(_)) {
            if !targets.contains(&id) {
                targets.push(id);
            }
        } else if single {
            return Err(EngineError::Other(format!("layer {} is {} {} layer, not a type layer", id.0, l.content.article(), l.content.kind_name())));
        }
    }
    if targets.is_empty() {
        return Err(EngineError::Other("select a type layer".into()));
    }
    Ok(targets)
}

pub(crate) fn has_format_target(s: &Session) -> std::result::Result<(), String> {
    format_targets(s, &Value::Null).map(|_| ()).map_err(|e| e.to_string())
}

/// One history step for a formatting batch. Structural text edits keep their singular helper.
pub(crate) fn with_text_targets(
    s: &mut Session,
    p: &Value,
    label: &str,
    mut f: impl FnMut(&mut TextLayer, (usize, usize)) -> Result<()>,
) -> Result<Vec<LayerId>> {
    let ids = format_targets(s, p)?;
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    for id in &ids {
        check_text_unlocked(doc, *id)?;
    }
    let damage = s.edit(label, |doc, _| {
        let (dpi, format) = (doc.resolution_dpi, doc.pixel_format());
        let mut damage = Some(photocraft_geom::Rect::EMPTY);
        for id in &ids {
            let Some(LayerContent::Text(t)) = doc.layer_mut(*id).map(|l| &mut l.content) else { return Err(EngineError::NoLayer(*id)) };
            let before = t.cache.as_ref().map(|c| c.tile_bounds());
            let range = if p.get("layers").is_none() || p.get("layer").is_some() { range_param(&t.text, p) } else { (0, t.text.len()) };
            f(t, range)?;
            if keeps_pixels(p) {
                refresh_undrawn(dpi, format, t);
            } else {
                refresh_at(dpi, format, t);
            }
            // An unknown old/new cache retains Session.edit's full-refresh fallback.
            damage = damage.zip(before).zip(t.cache.as_ref().map(|c| c.tile_bounds())).map(|((all, a), b)| all.union(&a).union(&b));
        }
        Ok(damage)
    })?;
    if let Some(d) = damage {
        s.hint_damage(d);
    }
    Ok(ids)
}

/// UI size/leading are measured after the layer transform; command callers otherwise use points.
fn shown_style_params<'a>(t: &TextLayer, p: &'a Value) -> Result<std::borrow::Cow<'a, Value>> {
    if p.get("metricsAsShown").and_then(Value::as_bool) != Some(true) {
        return Ok(std::borrow::Cow::Borrowed(p));
    }
    let scale = f64::from(t.shown_scale());
    let mut params = p.clone();
    for key in ["size", "leading", "leadingBy"] {
        if let Some(value) = p.get(key).and_then(Value::as_f64) {
            let value = value / scale;
            if !value.is_finite() || value.abs() > f64::from(f32::MAX) {
                return Err(bad("type.setStyle", "shown size and leading must convert to finite point values"));
            }
            params[key] = json!(value);
        }
    }
    Ok(std::borrow::Cow::Owned(params))
}

/// Whether a type layer still has the name it got from its text, so the name follows edits to
/// the text. A layer renamed to anything else keeps its name (#483). A duplicate's name ("Title
/// copy", "Title copy 2") still comes from its text, so the copy is renamed after its new text
/// as Photoshop does, unless the user typed that name (`typed`, #9023). A name the user gave is
/// theirs even when it reads like the text's ("teh cat" given with the text "teh cat"). The Type tool's new layer
/// starts under the document's generic "Layer N" name instead, which is *not* an automatic name:
/// it keeps it while its text is still being edited (`DocState::provisional_names`, also when the
/// text reads "Layer 1"), and takes the name of the text only when the commit sends `type.edit`
/// with `name` (#12047). On a layer without text "Layer N" is automatic: the tool gives it to one left empty (#33088).
pub(crate) fn is_auto_named(l: &Layer, typed: Option<&str>) -> bool {
    let LayerContent::Text(t) = &l.content else { return false };
    let auto = layer_name(&t.text);
    let previous = previous_layer_names(&t.text);
    // Duplicate Layer names a copy of "Title copy" "Title copy 2", not "Title copy copy". A saved copy of a
    // name an earlier rule gave counts too (#12047, #32910).
    let is_copy_of = |root: &str| copy_root(&l.name).is_some_and(|r| r == copy_root(root).unwrap_or(root));
    // The Type tool's name for a layer left without text (#33088), and its duplicate's.
    let is_numbered = || {
        t.text.is_empty()
            && copy_root(&l.name).unwrap_or(&l.name).strip_prefix("Layer ").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    typed != Some(l.name.as_str())
        && (l.name == auto || previous.contains(&l.name) || is_copy_of(&auto) || previous.iter().any(|p| is_copy_of(p)) || is_numbered())
}

/// Whether a type layer reads the provisional "Layer N" name the Type tool gave it (`given`) again,
/// as Undo can leave it after the first commit named it. It has no text-derived name then, so it
/// follows its text like an automatic name, unless the user typed that name (`typed`, #12047).
pub(crate) fn is_restored_provisional(l: &Layer, given: Option<&str>, typed: Option<&str>) -> bool {
    matches!(l.content, LayerContent::Text(_)) && given == Some(l.name.as_str()) && typed != Some(l.name.as_str())
}

/// Whether type layer `id` of the active document follows its text: an automatic name (or a restored
/// provisional one), and not the Type tool's provisional "Layer N" while its first edit is still open.
/// The same test `type.edit` makes before it changes the text. After the edit succeeds, pass the result to
/// [`forget_typed_name`].
pub fn follows_text(s: &Session, id: LayerId) -> bool {
    let Some(d) = s.active() else { return false };
    let Some(l) = d.doc.layer(id) else { return false };
    let typed = typed_name(s, id);
    let given = d.provisional_given.get(&id).map(String::as_str);
    !d.provisional_names.contains(&id) && (is_auto_named(l, typed.as_deref()) || is_restored_provisional(l, given, typed.as_deref()))
}

/// Runs `f` on type layer `l`'s text; when the layer `follows` its text (see [`follows_text`], decided
/// before the edit) and the text changed, names it after the new text. Check Spelling, Find and Replace
/// Text and glyph insertion rename an auto-named layer as `type.edit` does (#26495).
pub(crate) fn edit_text_renaming(l: &mut Layer, follows: bool, f: impl FnOnce(&mut TextLayer)) {
    let LayerContent::Text(t) = &mut l.content else { return };
    let old = follows.then(|| t.text.clone());
    f(t);
    if old.is_some_and(|old| old != t.text) {
        l.name = layer_name(&t.text);
    }
}

/// The name the user last gave layer `id` in the active document, if any (see
/// [`crate::DocState::typed_names`]).
pub(crate) fn typed_name(s: &Session, id: LayerId) -> Option<String> {
    s.active().and_then(|d| d.typed_names.get(&id)).cloned()
}

/// Records that the user named layer `id` of the active document `name` (#9023).
pub(crate) fn note_typed_name(s: &mut Session, id: LayerId, name: &str) {
    if let Some(d) = s.active_mut() {
        d.typed_names.insert(id, name.to_string());
    }
}

/// After a successful text edit of layer `id` that `followed` its text (see [`follows_text`]): a typed name still on
/// record is one the layer no longer had, as after Undo of the rename, so it is forgotten. An automatic rename to that
/// same text is the text's name, not the user's, and keeps following the text. A failed edit forgets nothing, so a
/// Redo of the rename stays the user's.
pub(crate) fn forget_typed_name(s: &mut Session, id: LayerId, followed: bool) {
    if followed && let Some(d) = s.active_mut() {
        d.typed_names.remove(&id);
    }
}

/// The name a Duplicate Layer copy was made from: "Title" for "Title copy" or "Title copy 2".
fn copy_root(name: &str) -> Option<&str> {
    let (root, rest) = name.rsplit_once(" copy")?;
    (rest.is_empty() || rest.strip_prefix(' ').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))).then_some(root)
}

/// How long a name taken from the text may be: the reference application cuts it at 63
/// *characters*, not bytes (#12047).
const LAYER_NAME_MAX_CHARS: usize = 63;

/// The name a type layer gets from its text: every line, with a space where a line breaks, so
/// "Hello\nB CA" is "Hello B CA" (#32910), cut at [`LAYER_NAME_MAX_CHARS`] characters. A line's
/// leading and trailing spaces are trimmed and a blank line adds nothing, as they always did;
/// empty (or all-space) text falls back to "Type Layer". The Type tool gives a new layer the
/// document's next "Layer N" name instead until its first commit (#12047), gives one to an existing
/// layer that still follows its text and is committed without it (#33088), and names a layer
/// whose text was already set (a script's `type.create`) with this.
pub fn layer_name(text: &str) -> String {
    let name = joined_lines(text, " ");
    if name.is_empty() { "Type Layer".into() } else { name }
}

/// The trimmed, non-blank lines of `text` with `separator` between them, cut at
/// [`LAYER_NAME_MAX_CHARS`] characters.
fn joined_lines(text: &str, separator: &str) -> String {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    lines.join(separator).chars().take(LAYER_NAME_MAX_CHARS).collect()
}

/// The names earlier rules gave a type layer: before #12047 its first non-empty line, at most 40
/// characters; before #32910 its lines without a separator. Documents saved with them keep
/// following their text, so `is_auto_named` still recognises them.
fn previous_layer_names(text: &str) -> [String; 2] {
    let first = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    [first.chars().take(40).collect(), joined_lines(text, "")]
}

fn info(s: &Session, p: &Value) -> Result<Value> {
    let id = crate::commands::explicit_layer(s, p)?.or_else(|| s.type_info_default_layer()).map_or_else(|| layer_id(s, p), Ok)?;
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let l = d.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    let LayerContent::Text(t) = &l.content else {
        return Err(EngineError::Other(format!("layer {} is not a type layer", id.0)));
    };
    let text = &t.text;
    let mut at = 0;
    let runs: Vec<Value> = t
        .char_runs()
        .into_iter()
        .map(|r| {
            let v = json!({ "start": char_at(text, at), "end": char_at(text, at + r.len), "style": r.style });
            at += r.len;
            v
        })
        .collect();
    let mut at = 0;
    let paragraphs: Vec<Value> = t
        .paragraph_runs()
        .into_iter()
        .map(|r| {
            let v = json!({ "start": char_at(text, at), "end": char_at(text, at + r.len), "style": r.style });
            at += r.len;
            v
        })
        .collect();
    let layout = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner()).layout(t, d.doc.resolution_dpi);
    let lines: Vec<Value> = layout
        .lines
        .iter()
        .map(|ln| json!({ "start": char_at(text, ln.range.start), "end": char_at(text, ln.range.end), "baseline": ln.baseline, "x0": ln.x0, "x1": ln.x1, "ascent": ln.ascent, "descent": ln.descent }))
        .collect();
    let bounds = t.cache.as_ref().map(|c| c.content_bounds()).map(|r| json!([r.x0, r.y0, r.x1, r.y1]));
    let warnings = crate::type_extra_cmds::missing_font_warnings_for_layer(t);
    let mut out = json!({
        "layer": id.0,
        "text": text,
        "shape": t.shape,
        "transform": t.transform.m,
        "antialias": t.antialias,
        "orientation": t.orientation,
        "warp": t.warp,
        "runs": runs,
        "paragraphs": paragraphs,
        "lines": lines,
        "bounds": bounds,
        "pxPerPt": layout.px_per_pt,
    });
    if !warnings.is_empty() {
        out["warnings"] = json!(warnings);
    }
    cut_text::report(&d.doc, id, Some(&layout), &mut out);
    Ok(out)
}

/// A type layer (not yet rendered or added) from `type.create`'s params: text, point `x`/`y` or
/// paragraph `box`, `orientation`, character and paragraph keys, starting from plain type in the
/// foreground colour. Shared with the Type Mask tools' `type.createSelection`.
pub fn new_text_layer(s: &Session, p: &Value, cmd: &str) -> Result<TextLayer> {
    crate::commands::check_f32_values(cmd, p)?;
    let orientation = match p.get("orientation") {
        None => Orientation::Horizontal,
        Some(Value::String(value)) if value == "horizontal" => Orientation::Horizontal,
        Some(Value::String(value)) if value == "vertical" => Orientation::Vertical,
        _ => return Err(bad(cmd, "orientation must be horizontal or vertical")),
    };
    check_kerning(p).map_err(|m| bad(cmd, m))?;
    check_size_tracking(p).map_err(|m| bad(cmd, m))?;
    check_list(p).map_err(|m| bad(cmd, m))?;
    let text = norm_text(p.get("text").and_then(Value::as_str).unwrap_or(""));
    let mut style = CharStyle { font_family: photocraft_text::fonts::DEFAULT_FAMILY.into(), ..Default::default() };
    let mut para = ParagraphStyle::default();
    let fg = s.tools.foreground;
    style.color = Color::rgba(fg[0], fg[1], fg[2], fg[3]);
    apply_char_props(&mut style, p);
    apply_para_props(&mut para, p);
    let (shape, transform) = match p.get("box").and_then(Value::as_array) {
        Some(b) if b.len() == 4 => {
            let v: Vec<f32> = b.iter().map(|x| x.as_f64().unwrap_or(0.0) as f32).collect();
            if v[2] <= 0.0 || v[3] <= 0.0 {
                return Err(bad(cmd, "box width and height must be positive"));
            }
            (TextShape::Box { x: 0.0, y: 0.0, width: v[2], height: v[3] }, Affine::translate(f64::from(v[0]), f64::from(v[1])))
        }
        _ => (TextShape::Point, Affine::translate(f32p(p, "x").unwrap_or(0.0).into(), f32p(p, "y").unwrap_or(0.0).into())),
    };
    let mut t = TextLayer {
        runs: vec![TextRun { len: text.len(), style }],
        paragraphs: vec![ParagraphRun { len: text.len(), style: para }],
        text,
        shape,
        transform,
        orientation,
        ..Default::default()
    };
    t.sync_summary();
    Ok(t)
}

/// Whether `type.create` can run: a document is open, and its colour mode keeps type layers
/// (#17921). The reference application makes no type layer in Indexed Color, Bitmap and
/// Multichannel documents by any route it was measured with, so the command (and its menu entry,
/// action steps and MCP calls) is refused there with the mode's name, as Layer › New's other
/// entries are ([`crate::edit_cmds::layer_new_mode_enabled`]). Duotone was not measured and keeps
/// today's behaviour.
///
/// The Type tools are the exception: they edit and show their text on a working layer in these
/// modes too, and their commit decides what it becomes ([`commits_as_selection`]). They set
/// [`Session::type_tool_working_layer`] while their gesture makes that layer, which nothing a
/// command, action or automation request sends can do.
fn type_create_enabled(s: &Session) -> std::result::Result<(), String> {
    if s.type_tool_working_layer {
        return has_doc(s);
    }
    crate::edit_cmds::layer_new_mode_enabled(s)
}

/// The name of the history state a new horizontal type layer makes: what `type.create` records
/// (vertical text is "New Vertical Type Layer", #12058), and what the
/// Type tool's commit keeps in the modes [`commits_as_selection`] names (#12041).
pub const NEW_TYPE_LAYER_LABEL: &str = "New Type Layer";

/// Whether committing Type-tool text `t` in colour mode `mode` leaves no type layer, but a
/// selection in the shape of its glyphs, as Photoshop does in its Indexed Color and Bitmap
/// documents (#12041), with the glyphs also painted into the image layer (#17918: the tool runs
/// `type.createSelection` with `fillGlyphs`).
///
/// Both halves of the answer come from the issue:
/// - the modes: Indexed Color and Bitmap are the two documents that keep no type layer;
/// - the text: only the horizontal point text the measurement describes - the tool "still lets you
///   click and type" and the commit leaves "a selection in the shape of the typed glyphs". Paragraph
///   (box) text and vertical type are on its *Not measured* list, whose rule is that an unmeasured
///   case keeps today's behaviour - and today's behaviour is the outcome that makes sense here
///   anyway: a coverage mask cannot give back a box that reflows or a column of stacked lines, so
///   the selection would end the editability the layer exists for. The Type Mask tools keep turning
///   both into the selection, as they do today: there the user asked for one.
///
/// The check belongs to the Type tool's commit (the Type Mask tools' `type.createSelection` with
/// `removeLayer`, which it already runs for `ed.mask`): the tools make the layer they edit and show
/// on canvas when the click lands (`pointer_up` in `ui-egui`), and the reference application still
/// lets you click and type in these modes and shows the text while editing; only its commit
/// differs. `type.create` itself is refused in these modes (#17921); the tools make their working
/// layer past that refusal with [`Session::type_tool_working_layer`].
pub fn commits_as_selection(mode: ColorMode, t: &TextLayer) -> bool {
    let measured = matches!(t.shape, TextShape::Point) && t.orientation == Orientation::Horizontal;
    measured && matches!(mode, ColorMode::Indexed | ColorMode::Bitmap)
}

/// Whether committing the Type-tool text on working layer `layer` leaves no type layer in a
/// Multichannel document (#17919): the glyphs are printed as 100 % ink, anti-aliased, into every
/// active ink channel and their outline is selected. Only the measured case qualifies: horizontal
/// point text in an 8-bit document whose channels [`crate::multichannel_cmds::active_inks`] can
/// name. Paragraph and vertical text, 16-bit documents and other targets keep their type layer.
/// The Type tool then runs `type.createSelection` with `removeLayer` and `fillInks`.
pub fn commits_as_ink_fill(st: &crate::DocState, layer: LayerId) -> bool {
    let Some(LayerContent::Text(t)) = st.doc.layer(layer).map(|l| &l.content) else { return false };
    matches!(t.shape, TextShape::Point) && t.orientation == Orientation::Horizontal && crate::multichannel_cmds::active_inks(st, Some(layer)).is_some()
}

/// Name the step the Type tool's commit made in such a document (#12041). The commit runs the Type
/// Mask tools' `type.createSelection` with `removeLayer` - the same conversion, coalesced into the
/// one step of the typing session - and that command names the step "Type Mask Tool", while Photoshop's
/// history state here is the type layer's own name.
///
/// An edit that does not carry the session's `coalesce` key (the Alt+arrow kerning step, which is
/// deliberately one state per press) ends the session's step, exactly as it does for the Type Mask
/// tools and for the plain type layer's rename on commit; the conversion is then a state of its own
/// and takes this name too. Photoshop repeats a state name whenever the same thing happens again,
/// so the two states read as the two type-layer steps they are.
pub fn name_selection_commit(s: &mut Session) {
    if let Some(st) = s.active_mut() {
        st.history.set_current_label(NEW_TYPE_LAYER_LABEL);
    }
}

/// The method an `antialias` parameter names; an unknown name is Smooth.
fn antialias_named(name: &str) -> AntiAlias {
    match name {
        "none" => AntiAlias::None,
        "sharp" => AntiAlias::Sharp,
        "crisp" => AntiAlias::Crisp,
        "strong" => AntiAlias::Strong,
        "windows" => AntiAlias::Windows,
        "windowsLcd" => AntiAlias::WindowsLcd,
        _ => AntiAlias::Smooth,
    }
}

const CHAR_PARAMS: &str = r##""font":str,"fontStyle":str,"weight":100..900,"italic":bool,"size":0.01..=1296 pt,"color":"#rrggbb"|[r,g,b,a],"tracking":-1000..=10000 (1/1000 em),"tsume":0..=100 % (blank taken from both sides of each character),"leading":pt|"auto","baselineShift":pt,"horizontalScale":%,"verticalScale":%,"underline":bool,"strikethrough":bool,"fauxBold":bool,"fauxItalic":bool,"kerning":1/1000em (manual, after each character)|"metrics"|"optical"|"off","caps":"normal|small|all","baseline":"normal|superscript|subscript","ligatures":bool,"discretionaryLigatures":bool,"rotateRoman":bool (vertical type: roman text turned 90° clockwise along the column; false = upright),"features":{"ss01":1},"variations":{"wght":650},"language":str,"digits":"asTyped|western|contextual|devanagari|bengali|gurmukhi|gujarati|odia|tamil|telugu|kannada|malayalam|arabicIndic|persian""##;

/// The Type commands: create and edit type layers, set styles, fill paths, and the queries about them.
pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "type.create",
            label: "New Type Layer",
            menu: &["Layer", "New"],
            shortcut: None,
            params: r##"{"x":px,"y":px (baseline anchor of point text),"text":str,"box":[x,y,w,h]? (paragraph text),"name":str?,"provisionalName":bool? (with "name": the Type tool's "Layer N", kept while the text is edited until a type.edit with "name"),"align":"left|center|right|justify…"?,"hangingPunctuation":bool?,"kinsoku":"none|jisWeak|jisMaximum"?,"mojikumi":"none|set1|set2|set3|set4"? (both kept and saved, no effect on the layout yet),"list":"none|bullet|numbered"|{"bullet":text,"start":n=1,"tier":n=0}|{"numbering":"decimal|lowerAlpha|upperAlpha|lowerRoman|upperRoman","suffix":text=".","start":n=1,"tier":n=0}|null? (a marker drawn before the paragraph, not part of its text),"wordSpacing"?,"letterSpacing"?,"glyphScaling"? (as in type.setStyle),"orientation":"horizontal|vertical"="horizontal","antialias":"none|sharp|crisp|strong|smooth|windows|windowsLcd"="smooth","aboveSelected":bool? (point text above several selected ungrouped layers), …character keys: "font","size":pt=12,"color",…}"##,
            enabled: type_create_enabled,
            journal: true,
            run: |s, p| {
                let mut t = new_text_layer(s, p, "type.create")?;
                if let Some(a) = p.get("antialias").and_then(Value::as_str) {
                    t.antialias = antialias_named(a);
                }
                let given = p.get("name").and_then(Value::as_str).map(str::to_string);
                let name = given.clone().unwrap_or_else(|| layer_name(&t.text));
                // The reference application names new vertical text after its tool (#12058).
                let label = if t.orientation == Orientation::Vertical { "New Vertical Type Layer" } else { NEW_TYPE_LAYER_LABEL };
                let top = if p.get("aboveSelected").and_then(Value::as_bool) == Some(true) && matches!(&t.shape, TextShape::Point) {
                    s.active().and_then(|st| crate::layer_place::topmost_ungrouped_selection(&st.doc, st.selected_layers()))
                } else {
                    None
                };
                let id = s.edit(label, |doc, active| {
                    refresh(doc, &mut t);
                    let anchor = top.or(*active);
                    let id = crate::layer_place::insert_new(doc, anchor, Layer::new(name, LayerContent::Text(t)), crate::layer_place::Place::AutoEditable);
                    *active = Some(id);
                    Ok(id)
                })?;
                if let Some(given) = given {
                    if p.get("provisionalName").and_then(Value::as_bool) == Some(true) {
                        if let Some(d) = s.active_mut() {
                            d.provisional_names.insert(id);
                            d.provisional_given.insert(id, given);
                        }
                    } else {
                        note_typed_name(s, id, &given);
                    }
                }
                let bounds = s.active().and_then(|d| d.doc.layer(id)).and_then(|l| l.surface()).map(|c| {
                    let r = c.content_bounds();
                    [r.x0, r.y0, r.x1, r.y1]
                });
                let mut out = json!({ "layer": id.0, "bounds": bounds, "boundsLTRB": bounds });
                if let Some(LayerContent::Text(t)) = s.active().and_then(|d| d.doc.layer(id)).map(|l| &l.content) {
                    let warnings = crate::type_extra_cmds::missing_font_warnings_for_layer(t);
                    if !warnings.is_empty() {
                        out["warnings"] = json!(warnings);
                    }
                }
                if let Some(d) = s.active() {
                    cut_text::report(&d.doc, id, None, &mut out);
                }
                warn_kinsoku_mojikumi(p, &mut out);
                Ok(out)
            },
        },
        CommandSpec {
            id: "edit.pasteSpecial.pasteWithoutFormatting",
            label: "Paste without Formatting",
            menu: &["Edit", "Paste Special"],
            shortcut: None,
            params: r#"{"layer":id?,"start":char,"end":char,"text":str,"coalesce":str? (active text-edit session),"runs":[{"start":char,"end":char,…character keys,"pastedStyle":{"features":[{"tag":str,"value":int}…]?,"variations":[{"axis":str,"value":number}…]?}?}]? (pending caret style, restricted to inserted text; a run's "pastedStyle" lists replace the inserted characters' features and variations instead of merging single keys; an empty list clears them)}"#,
            enabled: has_doc,
            journal: true,
            run: |s, p| {
                let command = "edit.pasteSpecial.pasteWithoutFormatting";
                let text = p.get("text").and_then(Value::as_str).ok_or_else(|| bad(command, "text is required"))?;
                if text.is_empty() { return Err(bad(command, "text is empty")); }
                let offset = |key| p.get(key).and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok()).ok_or_else(|| bad(command, "start and end must be character offsets"));
                let (start, end) = (offset("start")?, offset("end")?);
                if start > end {
                    return Err(bad(command, "end is before start"));
                }
                let runs = match p.get("runs") {
                    None | Some(Value::Null) => None,
                    Some(value) => Some(value.as_array().ok_or_else(|| bad(command, "runs must be an array"))?),
                };
                let label = if p.get("coalesce").and_then(Value::as_str).is_some() { "Edit Type Layer" } else { "Paste Text with no Formatting" };
                let caret = with_text_layer(s, p, label, |t, _, _| {
                    if end > t.text.chars().count() {
                        return Err(bad(command, "the selection is outside the text"));
                    }
                    let caret = start.saturating_add(norm_text(text).chars().count());
                    let mut styled_runs = Vec::new();
                    if let Some(runs) = runs {
                        styled_runs.try_reserve_exact(runs.len()).map_err(|_| bad(command, "style runs do not fit in memory"))?;
                        for run in runs {
                            let at = |key| run.get(key).and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok())
                                .ok_or_else(|| bad(command, "run start and end must be character offsets"));
                            let (a, b) = (at("start")?, at("end")?);
                            // A pending caret style must never restyle characters outside this paste.
                            if a < start || a >= b || b > caret {
                                return Err(bad(command, "run is outside the inserted text"));
                            }
                            check_kerning(run).map_err(|msg| bad(command, msg))?;
                            check_char_metrics(run).map_err(|msg| bad(command, msg))?;
                            crate::commands::check_f32_values(command, run)?;
                            // A pasted style's lists replace the target's as a whole (an empty list clears them), as
                            // typing with that style does; a run without them merges its single keys. Checked before
                            // anything changes.
                            let pasted = run.get("pastedStyle");
                            let list = |key: &str| {
                                pasted.and_then(|style| style.get(key)).filter(|value| !value.is_null()).map(|value| {
                                    if value.is_array() { Ok(value.clone()) } else { Err(bad(command, format!("pastedStyle.{key} must be an array"))) }
                                }).transpose()
                            };
                            let features: Option<Vec<FontFeature>> = list("features")?
                                .map(|value| serde_json::from_value(value).map_err(|error| bad(command, format!("pastedStyle.features: {error}"))))
                                .transpose()?;
                            let variations: Option<Vec<FontVariation>> = list("variations")?
                                .map(|value| serde_json::from_value(value).map_err(|error| bad(command, format!("pastedStyle.variations: {error}"))))
                                .transpose()?;
                            if variations.as_ref().is_some_and(|axes| axes.iter().any(|axis| !axis.value.is_finite())) {
                                return Err(bad(command, "pastedStyle.variations: variation values must be finite"));
                            }
                            styled_runs.push((a, b, run, features, variations));
                        }
                    }
                    let (a, b) = (byte_at(&t.text, start), byte_at(&t.text, end));
                    replace_text(t, a, b, text);
                    for (a, b, run, features, variations) in styled_runs {
                        let (a, b) = (byte_at(&t.text, a), byte_at(&t.text, b));
                        style_range(t, a, b, &|style| {
                            if run.get("resetVariations").and_then(Value::as_bool) == Some(true) {
                                style.variations.clear();
                            }
                            apply_char_props(style, run);
                            if let Some(features) = &features {
                                style.features.clone_from(features);
                            }
                            if let Some(variations) = &variations {
                                style.variations.clone_from(variations);
                            }
                        });
                    }
                    Ok(caret)
                })?;
                Ok(json!({"caret": caret}))
            },
        },
        CommandSpec {
            id: "type.edit",
            label: "Edit Type",
            menu: &[],
            shortcut: None,
            params: r##"{"layer":id?,"text":str? (replace all, styles kept),"replace":{"start":char,"end":char,"text":str}? (with "paragraph":{type.setStyle's paragraph keys}? set on the paragraph at start, in the same step),"runs":[{"start":char,"end":char,"resetVariations":bool? (clear inherited axes first),"pastedStyle":json?,…character keys}]?,"box":[x,y,w,h]? (to paragraph text),"point":[x,y]? (to point text),"move":[dx,dy]?,"transform":[a,b,c,d,e,f]?,"antialias":"none|sharp|crisp|strong|smooth|windows|windowsLcd"?,"name":str?,"provisionalName":bool? (with "name": the Type tool's "Layer N" for a layer left without text; the next text names the layer),"kerning":1/1000em|"metrics"|"optical"|"off"? (with "range":[startChar,endChar]?, default all),"kernPair":{"at":caretChar,"by":1/1000em}? (Alt+←/→: the pair before the caret becomes manual, its current kerning + by)}"##,
            enabled: has_doc,
            journal: true,
            run: |s, p| {
                let id = layer_id(s, p)?;
                let name = p.get("name").and_then(Value::as_str).map(str::to_string);
                check_kerning(p).map_err(|m| bad("type.edit", m))?;
                check_char_metrics(p).map_err(|m| bad("type.edit", m))?;
                check_antialias(p).map_err(|m| bad("type.edit", m))?;
                if let Some(para) = p.get("paragraph") {
                    check_list(para).map_err(|m| bad("type.edit", format!("paragraph: {m}")))?;
                    check_paragraph_values(para).map_err(|m| bad("type.edit", format!("paragraph: {m}")))?;
                }
                let mut pasted_styles = Vec::new();
                if let Some(Value::Array(runs)) = p.get("runs") {
                    let styles = &s.active().ok_or(EngineError::NoDocument)?.doc.text_styles.character;
                    for (i, r) in runs.iter().enumerate() {
                        check_kerning(r).map_err(|m| bad("type.edit", m))?;
                        // Checked before anything changes, so a bad run leaves the layer untouched (#714).
                        let start = r.get("start").and_then(Value::as_u64).unwrap_or(0);
                        if let Some(end) = r.get("end").and_then(Value::as_u64)
                            && end < start
                        {
                            return Err(bad("type.edit", format!("runs[{i}]: `end` ({end}) is before `start` ({start})")));
                        }
                        check_char_metrics(r).map_err(|m| bad("type.edit", m))?;
                        let pasted: Option<PastedCharStyle> = r
                            .get("pastedStyle")
                            .map(|value| serde_json::from_value(value.clone()))
                            .transpose()
                            .map_err(|error| bad("type.edit", format!("runs[{i}].pastedStyle: {error}")))?;
                        if pasted.as_ref().is_some_and(|style| style.variations.iter().any(|axis| !axis.value.is_finite())) {
                            return Err(bad("type.edit", format!("runs[{i}].pastedStyle: variation values must be finite")));
                        }
                        let sheet = pasted.as_ref().and_then(|style| style.style_sheet.as_ref()).and_then(|source| {
                            // The source id belongs to a different document when a run is pasted or an action is replayed.
                            styles.iter().find(|dest| dest.name == source.name && dest.attrs == source.attrs).map(|dest| dest.id)
                        });
                        pasted_styles.push((pasted, sheet));
                    }
                }
                let kern_pair = match p.get("kernPair") {
                    None => None,
                    Some(k) => {
                        let at = k.get("at").and_then(Value::as_u64).ok_or_else(|| bad("type.edit", "kernPair.at must be a caret position (character index)"))?;
                        let by = k
                            .get("by")
                            .and_then(Value::as_f64)
                            .filter(|v| v.is_finite() && v.abs() <= KERN_MAX)
                            .ok_or_else(|| bad("type.edit", "kernPair.by must be a number of 1/1000 em"))?;
                        Some((at as usize, by))
                    }
                };
                let label = if kern_pair.is_some() { "Kerning" } else { "Edit Type Layer" };
                with_text_layer_keeping(s, p, label, edit_keeps_pixels(p), |t, dpi, rename| {
                    if let Some((at, by)) = kern_pair {
                        // Photoshop's Alt+←/→: the pair before the caret becomes manually kerned,
                        // starting from what it shows now (its metrics/optical or manual value).
                        let n = t.text.chars().count();
                        if at == 0 || at >= n {
                            return Err(bad("type.edit", "kernPair needs a caret between two characters"));
                        }
                        let a = byte_at(&t.text, at - 1);
                        let b = byte_at(&t.text, at);
                        let now = {
                            let mut eng = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
                            eng.pair_kerning(t, dpi, a)
                        }
                        .ok_or_else(|| bad("type.edit", "no kerning pair at the caret (line break or line end)"))?;
                        let value = (f64::from(now.round()) + by).clamp(KERN_MIN, KERN_MAX) as f32;
                        style_range(t, a, b, &|st| {
                            st.kerning = Kerning::Off;
                            st.kern = value;
                        });
                    }
                    if p.get("kerning").is_some() {
                        let (a, b) = range_param(&t.text, p);
                        style_range(t, a, b, &|st| {
                            apply_char_props(st, &json!({ "kerning": p.get("kerning") }));
                        });
                    }
                    if let Some(v) = p.get("text").and_then(Value::as_str) {
                        // Replace only what changed, so the unchanged text keeps its character and
                        // paragraph styles (#8489) instead of the whole text taking the first one.
                        let v = norm_text(v);
                        let (a, b, new) = changed_span(&t.text, &v);
                        replace_text(t, a, b, new);
                    }
                    if let Some(r) = p.get("replace") {
                        let a = byte_at(&t.text, r.get("start").and_then(Value::as_u64).unwrap_or(0) as usize);
                        let b = byte_at(&t.text, r.get("end").and_then(Value::as_u64).map_or(usize::MAX, |x| x as usize));
                        let new = r.get("text").and_then(Value::as_str).unwrap_or("");
                        // A replacement inside one paragraph keeps it the same paragraph, with its own style, even when it
                        // removes all of the last paragraph's text (whose style run goes with it).
                        let within = !new.contains(['\r', '\n']) && !t.text.get(a..b.max(a)).unwrap_or("").contains(['\r', '\n']);
                        let own = within.then(|| paragraph_style_at(t, a));
                        replace_text(t, a, b.max(a), new);
                        // The paragraph keys go in the same step: they style the paragraph the replacement is at.
                        let para = p.get("paragraph");
                        if own.is_some() || para.is_some() {
                            style_paragraphs(t, a, a, &|st| {
                                if let Some(own) = &own {
                                    st.clone_from(own);
                                }
                                if let Some(para) = para {
                                    apply_para_props(st, para);
                                }
                            });
                        }
                    }
                    if let Some(Value::Array(runs)) = p.get("runs") {
                        for (r, (pasted, sheet)) in runs.iter().zip(&pasted_styles) {
                            let a = byte_at(&t.text, r.get("start").and_then(Value::as_u64).unwrap_or(0) as usize);
                            let b = byte_at(&t.text, r.get("end").and_then(Value::as_u64).map_or(usize::MAX, |x| x as usize));
                            style_range(t, a, b, &|st| {
                                if r.get("resetVariations").and_then(Value::as_bool) == Some(true) {
                                    st.variations.clear();
                                }
                                apply_char_props(st, r);
                                if let Some(pasted) = pasted {
                                    pasted.apply(st, *sheet);
                                }
                            });
                        }
                    }
                    let lin = t.transform.m;
                    if let Some(b) = p.get("box").and_then(Value::as_array).filter(|b| b.len() == 4) {
                        let mut v = [0.0; 4];
                        for (slot, x) in v.iter_mut().zip(b) {
                            *slot = x.as_f64().unwrap_or(0.0);
                        }
                        apply_box(t, v);
                    }
                    if let Some(pt) = p.get("point").and_then(Value::as_array).filter(|b| b.len() == 2) {
                        t.shape = TextShape::Point;
                        t.transform = Affine { m: [lin[0], lin[1], lin[2], lin[3], pt[0].as_f64().unwrap_or(0.0), pt[1].as_f64().unwrap_or(0.0)] };
                    }
                    if let Some(d) = p.get("move").and_then(Value::as_array).filter(|b| b.len() == 2) {
                        t.transform.m[4] += d[0].as_f64().unwrap_or(0.0);
                        t.transform.m[5] += d[1].as_f64().unwrap_or(0.0);
                    }
                    if let Some(m) = p.get("transform").and_then(Value::as_array).filter(|b| b.len() == 6) {
                        for (i, v) in m.iter().enumerate() {
                            t.transform.m[i] = v.as_f64().unwrap_or(t.transform.m[i]);
                        }
                    }
                    if let Some(a) = p.get("antialias").and_then(Value::as_str) {
                        t.antialias = antialias_named(a);
                    }
                    // The rename lands in the same undo step as the edit (#497).
                    *rename = name.clone();
                    Ok(())
                })?;
                let mut out = info(s, &json!({ "layer": id.0 }))?;
                // `paragraph` styles the paragraph of a replacement; without one nothing was set.
                if let Some(para) = p.get("paragraph").filter(|_| p.get("replace").is_some()) {
                    warn_kinsoku_mojikumi(para, &mut out);
                }
                Ok(out)
            },
        },
        CommandSpec {
            id: "type.setStyle",
            label: "Set Type Style",
            menu: &[],
            shortcut: None,
            params: Box::leak(
                format!(r##"{{"layer":id? or "layers":[id,…]? (default selected Type layers),"range":[startChar,endChar]? (single layer; default all),"metricsAsShown":bool=false (size/leading/leadingBy include each layer's transform scale), {CHAR_PARAMS}, relative steps from each character's own value: "leadingBy":pt (auto leading starts from its laid-out value; result 0.01..=5000),"baselineShiftBy":pt (result -5000..=5000),"trackingBy":1/1000 em (result -1000..=10000), paragraph keys: "align":"left|center|right|justify|justifyCenter|justifyRight|justifyAll","firstLineIndent":pt,"startIndent":pt,"endIndent":pt,"spaceBefore":pt,"spaceAfter":pt,"autoLeading":0..500 %,"direction":"auto|ltr|rtl","hyphenate":bool,"hyphenateWordSize":3..=26 (words with more letters hyphenate),"hyphenateAfterFirst":1..=15,"hyphenateBeforeLast":1..=15 (fewest letters on each side of the hyphen),"hyphenateLimit":0..=25 (hyphenated lines in a row, 0 = no limit),"hyphenationZone":0..=8640 (px a line must be left with to hyphenate; not for justified text),"hyphenateCapitalized":bool,"hangingPunctuation":bool (box text: punctuation at a line's ends stands outside the text edge),"kinsoku":"none|jisWeak|jisMaximum","mojikumi":"none|set1|set2|set3|set4" (both kept and saved, no effect on the layout yet),"wordSpacing":{{"minimum":n,"desired":n,"maximum":n}} (0..1000 % of the font's space; default 80, 100, 133),"letterSpacing":{{"minimum":n,"desired":n,"maximum":n}} (-100..500 % of the font's space, added after each character; default 0),"glyphScaling":{{"minimum":n,"desired":n,"maximum":n}} (50..200 % glyph width; default 100),"list":"none|bullet|numbered"|{{"bullet":text,"start":n=1,"tier":n=0}}|{{"numbering":"decimal|lowerAlpha|upperAlpha|lowerRoman|upperRoman","suffix":text=".","start":n=1,"tier":n=0}}|null (a marker drawn before each paragraph, not part of its text; numbered paragraphs that follow each other count up)}}"##)
                    .into_boxed_str(),
            ),
            enabled: has_doc,
            journal: true,
            run: |s, p| {
                check_kerning(p).map_err(|m| bad("type.setStyle", m))?;
                check_steps(p).map_err(|m| bad("type.setStyle", m))?;
                check_list(p).map_err(|m| bad("type.setStyle", m))?;
                if only_zero_vertical_scale(p) {
                    // A vertical scale of 0 % is ignored: nothing changes, so there is no state.
                    let ids = format_targets(s, p)?;
                    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
                    for id in &ids {
                        check_text_unlocked(doc, *id)?;
                    }
                    let id = ids.first().ok_or_else(|| EngineError::Other("select a type layer".into()))?;
                    return info(s, &json!({ "layer": id.0 }));
                }
                let ids = with_text_targets(s, p, style_label(p), |t, (a, b)| {
                    let props = shown_style_params(t, p)?;
                    check_size_tracking(&props).map_err(|m| bad("type.setStyle", m))?;
                    let mut probe = CharStyle::default();
                    if apply_char_props(&mut probe, &props) {
                        style_range(t, a, b, &|st| {
                            apply_char_props(st, &props);
                        });
                    }
                    step_char_metrics(t, a, b, &props);
                    let mut pprobe = ParagraphStyle::default();
                    if apply_para_props(&mut pprobe, p) {
                        style_paragraphs(t, a, b, &|st| {
                            apply_para_props(st, p);
                        });
                    }
                    Ok(())
                })?;
                let id = ids.first().ok_or_else(|| EngineError::Other("select a type layer".into()))?;
                let mut out = info(s, &json!({ "layer": id.0 }))?;
                // The result describes the first layer; the box of any other can be too small as well.
                if let Some(d) = s.active() {
                    for other in ids.iter().skip(1) {
                        cut_text::warn(&d.doc, *other, &mut out);
                    }
                }
                warn_kinsoku_mojikumi(p, &mut out);
                Ok(out)
            },
        },
        CommandSpec {
            id: "type.pasteTextAttributes",
            label: "Paste Text Attributes",
            menu: &["Edit", "Paste Special"],
            shortcut: None,
            params: Box::leak(
                format!(
                    r##"{{"layer":id? or "layers":[id,…]? (default selected Type layers),"range":[startChar,endChar]? (single layer; default all),"fromLayer":id? (copy the character and paragraph attributes from another type layer),"fromRange":[startChar,endChar]? (character range on fromLayer, whose first character and its paragraph are the source; default first char),"style":object? (character attributes object),"paragraph":{{"align":"left|center|right|justify|justifyLeft|justifyCenter|justifyRight|justifyAll","firstLineIndent":pt,"startIndent":pt,"endIndent":pt,"spaceBefore":pt,"spaceAfter":pt,"hyphenate":bool}}? (applied to every paragraph the range touches, or the caret's for an empty range; each key given wins over fromLayer's, null leaves it),"metricsAsShown":bool=false, {CHAR_PARAMS}}}"##
                )
                .into_boxed_str(),
            ),
            enabled: has_doc,
            journal: true,
            run: paste_text_attributes,
        },
        CommandSpec {
            id: "type.rasterize",
            label: "Rasterize Type",
            menu: &[], // Layer › Rasterize has its own Type entry, `layer.rasterize.type` (#30594)
            shortcut: None,
            params: r##"{"layer":id?}"##,
            enabled: has_doc,
            journal: true,
            run: |s, p| {
                let id = layer_id(s, p)?;
                rasterize_type_layers(s, &[id])?;
                Ok(json!({ "layer": id.0 }))
            },
        },
        CommandSpec {
            id: "type.info",
            label: "Type Layer Info",
            menu: &[],
            shortcut: None,
            params: r##"{"layer":id?} → text, runs/paragraphs (char offsets + styles), shape, transform, laid-out lines (text space px), bounds, "textCut":{"drawn","characters","heightNeeded" (vertical type: "widthNeeded")} when the box hides text"##,
            enabled: has_doc,
            journal: false,
            run: |s, p| info(s, p),
        },
        CommandSpec {
            id: "type.fonts",
            label: "List Fonts",
            menu: &[],
            shortcut: None,
            params: r##"{"family":str? (faces of one family)}"##,
            enabled: |_| Ok(()),
            journal: false,
            run: |_, p| {
                let mut eng = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
                match p.get("family").and_then(Value::as_str) {
                    Some(f) => {
                        let faces: Vec<Value> = eng.fonts.faces(f).into_iter().map(|x| json!({ "family": x.family, "style": x.style, "postscriptName": x.postscript_name, "weight": x.weight, "italic": x.italic, "axes": x.axes })).collect();
                        Ok(json!({ "faces": faces }))
                    }
                    None => Ok(json!({ "families": eng.fonts.families() })),
                }
            },
        },
        size_key("type.increaseSize", "Increase Type Size", "Cmd+Shift+.", |s, p| step_size(s, p, true, SizeStep::One)),
        size_key("type.decreaseSize", "Decrease Type Size", "Cmd+Shift+,", |s, p| step_size(s, p, false, SizeStep::One)),
        size_key("type.increaseSizeMore", "Increase Type Size by 5", "Cmd+Alt+Shift+.", |s, p| step_size(s, p, true, SizeStep::Five)),
        size_key("type.decreaseSizeMore", "Decrease Type Size by 5", "Cmd+Alt+Shift+,", |s, p| step_size(s, p, false, SizeStep::Five)),
    ]
}

fn has_type_layer(s: &Session) -> std::result::Result<(), String> {
    let st = s.active().ok_or("no document open")?;
    match st.active_layer.and_then(|id| st.doc.layer(id)) {
        Some(l) if matches!(l.content, LayerContent::Text(_)) => Ok(()),
        _ => Err("the active layer is not a type layer".into()),
    }
}

/// Photoshop's ⇧⌘> / ⇧⌘< (⌥ for bigger steps). On a US keyboard > and < share the . and , keys.
fn size_key(id: &'static str, label: &'static str, shortcut: &'static str, run: fn(&mut Session, &Value) -> Result<Value>) -> CommandSpec {
    CommandSpec {
        id,
        label,
        menu: &[],
        shortcut: Some(shortcut),
        params: r##"{"layer":id?,"range":[startChar,endChar]? (default all),"by":pt? (as the layer appears)}"##,
        enabled: has_type_layer,
        journal: true,
        run,
    }
}

/// The default step of a size key: ⇧⌘> / ⇧⌘< alone, or with ⌥.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SizeStep {
    One,
    Five,
}

/// The smallest size the keys' own steps reach, as in the reference (the size field goes lower).
const SIZE_KEY_MIN_PT: f32 = 1.0;

/// Grows or shrinks every character in the range by `by` points as the layer appears, so mixed
/// sizes keep their differences and a scaled layer steps in the points its size field shows.
/// Without `by` the keys step as the reference's: 1 pt stops at 1 and 1296 pt, and a 5 pt step
/// that would pass them leaves that size as it is. An explicit `by`, and a size already below
/// 1 pt, clamp to the whole type size range.
fn step_size(s: &mut Session, p: &Value, up: bool, step: SizeStep) -> Result<Value> {
    let id = layer_id(s, p)?;
    let explicit = f32p(p, "by").filter(|v| v.is_finite());
    let default_by = match step {
        SizeStep::One => 1.0,
        SizeStep::Five => 5.0,
    };
    let by = explicit.unwrap_or(default_by).abs().min(TYPE_SIZE_MAX_PT as f32);
    let (min, max) = (TYPE_SIZE_MIN_PT as f32, TYPE_SIZE_MAX_PT as f32);
    let signed = if up { by } else { -by };
    // The size a run of stored size `size` takes on a layer shown at scale `k`. The keys' own
    // limits apply to the size the field shows (stored size times the layer's scale), so a scaled
    // layer stops at a shown 1 and 1296 pt.
    let stepped = |size: f32, k: f32| {
        if (!up && size <= min) || (up && size >= max) {
            return size;
        }
        let shown = size * k;
        let next = shown + signed;
        if explicit.is_some() || shown < SIZE_KEY_MIN_PT {
            (size + signed / k).clamp(min, max)
        } else if step == SizeStep::Five && !(SIZE_KEY_MIN_PT..=max).contains(&next) {
            size
        } else {
            (next.clamp(SIZE_KEY_MIN_PT, max) / k).clamp(min, max)
        }
    };
    // A selection whose sizes the step leaves as they are (at the keys' limits, or a refused
    // 5 pt step) cannot change: do not start an edit, which would still create a history step.
    if let Some(doc) = s.active().map(|state| &state.doc)
        && let Some(layer) = doc.layer(id)
        && let LayerContent::Text(text) = &layer.content
    {
        let (start, end) = range_param(&text.text, p);
        let mut from = 0;
        let mut touched = text.text.is_empty();
        let k = text.shown_scale();
        let unchanged = text.char_runs().iter().all(|run| {
            let to = from + run.len;
            let selected = text.text.is_empty() || (start < end && from < end && start < to);
            from = to;
            touched |= selected;
            !selected || stepped(run.style.size_pt, k) == run.style.size_pt
        });
        if unchanged && touched {
            check_text_unlocked(doc, id)?;
            return info(s, &json!({ "layer": id.0 }));
        }
    }
    with_text_layer(s, p, "Change Type Size", |t, _, _| {
        let k = t.shown_scale();
        let (a, b) = range_param(&t.text, p);
        style_range(t, a, b, &|st| st.size_pt = stepped(st.size_pt, k));
        Ok(())
    })?;
    info(s, &json!({ "layer": id.0 }))
}

/// The paragraph attributes a paste of text attributes carries, as the command's `paragraph` object (#28246). Lists,
/// auto leading, direction and the link to a named paragraph style are not part of it.
pub fn pasted_paragraph(style: &ParagraphStyle) -> Value {
    let align = match style.align {
        TextAlign::Left => "left",
        TextAlign::Center => "center",
        TextAlign::Right => "right",
        TextAlign::JustifyLeft => "justifyLeft",
        TextAlign::JustifyCenter => "justifyCenter",
        TextAlign::JustifyRight => "justifyRight",
        TextAlign::JustifyAll => "justifyAll",
    };
    json!({
        "align": align,
        "firstLineIndent": style.first_line_indent_pt,
        "startIndent": style.start_indent_pt,
        "endIndent": style.end_indent_pt,
        "spaceBefore": style.space_before_pt,
        "spaceAfter": style.space_after_pt,
        "hyphenate": style.hyphenate,
    })
}

/// Validates the `paragraph` object of `type.pasteTextAttributes`: only the keys of [`pasted_paragraph`], each a value
/// the command can apply. A null leaves that attribute as it is.
fn check_pasted_paragraph(p: &Value) -> std::result::Result<(), String> {
    let paragraph = match p.get("paragraph") {
        None | Some(Value::Null) => return Ok(()),
        Some(v) => v.as_object().ok_or("`paragraph` must be an object")?,
    };
    for (key, value) in paragraph {
        let expected = match key.as_str() {
            "align" => {
                let known = ["left", "center", "right", "justify", "justifyLeft", "justifyCenter", "justifyRight", "justifyAll"];
                (!value.as_str().is_some_and(|v| known.contains(&v))).then(|| format!("one of {}", known.join(", ")))
            }
            "firstLineIndent" | "startIndent" | "endIndent" | "spaceBefore" | "spaceAfter" => {
                f32p(&Value::Object(paragraph.clone()), key).is_none().then(|| "a number of points".to_string())
            }
            "hyphenate" => (!value.is_boolean()).then(|| "true or false".to_string()),
            _ => return Err(format!("`paragraph.{key}` is not an attribute this command pastes")),
        };
        if let Some(expected) = expected.filter(|_| !value.is_null()) {
            return Err(format!("`paragraph.{key}` must be {expected}"));
        }
    }
    Ok(())
}

/// The character style of the first copied character of `src`, and its paragraph's attributes.
fn copied_attributes(src: &TextLayer, p: &Value) -> (CharStyle, Value) {
    let first = p.get("fromRange").and_then(Value::as_array).and_then(|r| r.first()).and_then(Value::as_u64).unwrap_or(0) as usize;
    let at = Some(byte_at(&src.text, first)).filter(|at| *at < src.text.len()).unwrap_or(0);
    let mut end = 0usize;
    let mut style = CharStyle::default();
    for run in src.char_runs() {
        style = run.style;
        end = end.saturating_add(run.len);
        if at < end {
            break;
        }
    }
    (style, pasted_paragraph(&shown_paragraph_style_at(src, at)))
}

/// Whether `range` is an explicit empty range: a bare caret.
fn is_caret(p: &Value) -> bool {
    p.get("range").and_then(Value::as_array).is_some_and(|r| r.len() == 2 && matches!((r[0].as_u64(), r[1].as_u64()), (Some(a), Some(b)) if a == b))
}

/// The type layer `fromLayer` names; another kind of layer is refused, because the copied attributes come from it.
fn source_layer<'a>(doc: &'a Document, src_id: u64, cmd: &str) -> Result<&'a TextLayer> {
    let src_layer = doc.layer(LayerId(src_id)).ok_or(EngineError::NoLayer(LayerId(src_id)))?;
    match &src_layer.content {
        LayerContent::Text(src) => Ok(src),
        _ => Err(bad(cmd, format!("fromLayer {src_id} is not a type layer"))),
    }
}

/// The paragraph attributes a paste applies: the copied ones (if any) with each key given in `paragraph` over them;
/// `None` when there are none.
fn paragraph_to_paste(copied: Option<Value>, p: &Value) -> Option<Value> {
    let mut paragraph = copied.unwrap_or_else(|| json!({}));
    for (key, value) in p.get("paragraph").and_then(Value::as_object).into_iter().flatten().filter(|(_, v)| !v.is_null()) {
        paragraph[key] = value.clone();
    }
    Some(paragraph).filter(|v| apply_para_props(&mut ParagraphStyle::default(), v))
}

/// The refusal of an empty `range` (a caret) over `layers` without `layer`, when paragraph attributes apply: a caret
/// is in one layer.
const CARET_IN_ONE_LAYER: &str = "an empty `range` is a caret in one layer: give `layer`, not `layers`";

/// The styles each paragraph of `t` shows, in order: those of the runs inside it (neighbours of one style as one), or
/// the style at its start when it has no bytes. Unlike the stored run lists, this does not tell apart a layer whose
/// neighbouring runs of one style are split (a PSD import) or lack the empty final run from one that has them merged.
fn paragraph_styles(t: &TextLayer) -> Vec<Vec<ParagraphStyle>> {
    let runs = t.paragraph_runs();
    photocraft_text::layout::split_paragraphs(&t.text)
        .into_iter()
        .map(|pr| {
            let mut styles: Vec<ParagraphStyle> = Vec::new();
            let mut at = 0usize;
            for r in &runs {
                let (s, e) = (at, at.saturating_add(r.len));
                at = e;
                if r.len > 0 && s < pr.end && e > pr.start && styles.last() != Some(&r.style) {
                    styles.push(r.style.clone());
                }
            }
            if styles.is_empty() {
                styles.push(paragraph_style_at(t, pr.start));
            }
            styles
        })
        .collect()
}

/// Whether a caret or range paste of `paragraph` over bytes `a..b` changes the style of any paragraph of `t`, in any
/// run of it. The probe copies the text and the paragraph runs only, which is all `style_paragraphs` reads.
fn paragraphs_change(t: &TextLayer, (a, b): (usize, usize), paragraph: &Value) -> bool {
    let mut probe = TextLayer { text: t.text.clone(), paragraphs: t.paragraphs.clone(), ..Default::default() };
    let before = paragraph_styles(&probe);
    style_paragraphs(&mut probe, a, b, &|st| {
        apply_para_props(st, paragraph);
    });
    paragraph_styles(&probe) != before
}

/// The `check_params` refusals of `type.pasteTextAttributes` that need the document: a `fromLayer` that is not a type
/// layer, and a caret over `layers` without `layer` when paragraph attributes apply.
fn check_paste_target_shape(s: &Session, p: &Value) -> Result<()> {
    const CMD: &str = "type.pasteTextAttributes";
    let Some(st) = s.active() else { return Ok(()) };
    let copied = match p.get("fromLayer").and_then(Value::as_u64) {
        Some(src_id) => Some(copied_attributes(source_layer(&st.doc, src_id, CMD)?, p).1),
        None => None,
    };
    if is_caret(p) && p.get("layers").is_some() && p.get("layer").is_none() && paragraph_to_paste(copied, p).is_some() {
        return Err(bad(CMD, CARET_IN_ONE_LAYER));
    }
    Ok(())
}

/// Applies copied text attributes to the target type layer without changing any characters: the character attributes
/// to the selected range (#19578), the paragraph attributes to every paragraph the range touches (#28246). An explicit
/// empty range (bare caret) takes the paragraph attributes only. With no attributes (plain clipboard text) the target
/// keeps its own and records no edit; so does a paragraph-only paste that changes no touched paragraph.
fn paste_text_attributes(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "type.pasteTextAttributes";
    check_pasted_paragraph(p).map_err(|m| bad(CMD, m))?;
    let ids = format_targets(s, p)?;
    let first = *ids.first().ok_or_else(|| EngineError::Other("select a type layer".into()))?;
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    for id in &ids {
        check_text_unlocked(doc, *id)?;
    }

    let caret = is_caret(p);

    // Source 1: another type layer's first copied character (`fromRange`, default char 0) and its paragraph.
    let copied = match p.get("fromLayer").and_then(Value::as_u64) {
        Some(src_id) => Some(copied_attributes(source_layer(doc, src_id, CMD)?, p)),
        None => None,
    };
    let (source, copied_paragraph) = copied.unzip();
    let paragraph = paragraph_to_paste(copied_paragraph, p);
    let paste_paragraph = |t: &mut TextLayer, a: usize, b: usize| {
        if let Some(paragraph) = &paragraph {
            style_paragraphs(t, a, b, &|st| {
                apply_para_props(st, paragraph);
            });
        }
    };

    if caret {
        if paragraph.is_some() && p.get("layers").is_some() && p.get("layer").is_none() {
            return Err(bad(CMD, CARET_IN_ONE_LAYER));
        }
        // A paragraph that has the attributes already, in every run, records no edit.
        let changes = paragraph.as_ref().is_some_and(|paragraph| {
            let Some(LayerContent::Text(t)) = doc.layer(first).map(|l| &l.content) else { return false };
            paragraphs_change(t, range_param(&t.text, p), paragraph)
        });
        if changes {
            with_text_targets(s, p, "Paste Text Attributes", |t, (a, b)| {
                paste_paragraph(t, a, b);
                Ok(())
            })?;
        }
        return info(s, &json!({ "layer": first.0 }));
    }

    if let Some(source) = source {
        let ids = with_text_targets(s, p, "Paste Text Attributes", |t, (a, b)| {
            if a < b {
                style_range(t, a, b, &|st| *st = source.clone());
            }
            if a < b || t.text.is_empty() {
                paste_paragraph(t, a, b);
            }
            Ok(())
        })?;
        let id = ids.first().ok_or_else(|| EngineError::Other("select a type layer".into()))?;
        return info(s, &json!({ "layer": id.0 }));
    }

    // Source 2: explicit `style` object or top-level character props.
    let style_props = match p.get("style") {
        Some(v) if v.is_object() => v,
        Some(_) => return Err(bad(CMD, "`style` must be an object")),
        None => p,
    };
    let metrics_as_shown = p.get("metricsAsShown").and_then(Value::as_bool) == Some(true);
    check_kerning(style_props).map_err(|m| bad(CMD, m))?;
    if metrics_as_shown {
        let mut merged = style_props.clone();
        if let Some(obj) = merged.as_object_mut() {
            obj.insert("metricsAsShown".into(), json!(true));
        }
        for id in &ids {
            if let Some(LayerContent::Text(t)) = doc.layer(*id).map(|l| &l.content) {
                let props = shown_style_params(t, &merged)?;
                check_char_metrics(&props).map_err(|m| bad(CMD, m))?;
            }
        }
    } else {
        check_char_metrics(style_props).map_err(|m| bad(CMD, m))?;
    }
    let mut probe = CharStyle::default();
    let styles_characters = apply_char_props(&mut probe, style_props);
    if !styles_characters && paragraph.is_none() {
        // Clipboard text carried no attributes: keep the selection's.
        return info(s, &json!({ "layer": first.0 }));
    }
    if !styles_characters {
        // Paragraph attributes only: when every touched paragraph of every target has them already, nothing changes, so
        // no History step is recorded (as for a caret). This mirrors the targets' ranges and the empty-range rule of the
        // edit below.
        let changes = ids.iter().any(|id| {
            let Some(LayerContent::Text(t)) = doc.layer(*id).map(|l| &l.content) else { return true };
            let (a, b) = if p.get("layers").is_none() || p.get("layer").is_some() { range_param(&t.text, p) } else { (0, t.text.len()) };
            if a >= b && !t.text.is_empty() {
                return false;
            }
            paragraph.as_ref().is_none_or(|paragraph| paragraphs_change(t, (a, b), paragraph))
        });
        if !changes {
            return info(s, &json!({ "layer": first.0 }));
        }
    }
    let clear_features = style_props.get("features").and_then(Value::as_object).is_some();
    let clear_variations = style_props.get("variations").and_then(Value::as_object).is_some();
    let ids = with_text_targets(s, p, "Paste Text Attributes", |t, (a, b)| {
        let props = if metrics_as_shown {
            let mut merged = style_props.clone();
            if let Some(obj) = merged.as_object_mut() {
                obj.insert("metricsAsShown".into(), json!(true));
            }
            shown_style_params(t, &merged)?.into_owned()
        } else {
            style_props.clone()
        };
        check_char_metrics(&props).map_err(|m| bad(CMD, m))?;
        if styles_characters && a < b {
            style_range(t, a, b, &|st| {
                if clear_features {
                    st.features.clear();
                }
                if clear_variations {
                    st.variations.clear();
                }
                apply_char_props(st, &props);
            });
        }
        if a < b || t.text.is_empty() {
            paste_paragraph(t, a, b);
        }
        Ok(())
    })?;
    let id = ids.first().ok_or_else(|| EngineError::Other("select a type layer".into()))?;
    info(s, &json!({ "layer": id.0 }))
}

#[cfg(test)]
#[path = "type_auto_leading_range_tests.rs"]
mod auto_leading_range_tests;
#[path = "type_cut_text.rs"]
mod cut_text;
#[cfg(test)]
#[path = "type_cut_text_tests.rs"]
mod cut_text_tests;
#[cfg(test)]
#[path = "type_edit_antialias_values_tests.rs"]
mod edit_antialias_values_tests;
#[cfg(test)]
#[path = "type_hyphenation_limits_tests.rs"]
mod hyphenation_limits_tests;
#[cfg(test)]
#[path = "type_justification_spacing_tests.rs"]
mod justification_spacing_tests;
#[cfg(test)]
#[path = "type_rotate_roman_tests.rs"]
mod rotate_roman_tests;
#[cfg(test)]
#[path = "type_scale_zero_tests.rs"]
mod scale_zero_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
#[path = "type_paste_paragraph_attributes_tests.rs"]
mod type_paste_paragraph_attributes_tests;
#[cfg(test)]
#[path = "type_paste_text_attributes_tests.rs"]
mod type_paste_text_attributes_tests;
#[cfg(test)]
#[path = "type_vertical_history_name_tests.rs"]
mod vertical_history_name_tests;

#[cfg(test)]
#[path = "type_history_names_tests.rs"]
mod type_history_names_tests;

#[cfg(test)]
#[path = "type_default_styles_new_text_tests.rs"]
mod default_styles_new_text_tests;
