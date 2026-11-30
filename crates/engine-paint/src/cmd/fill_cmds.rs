//! Edit › Fill… (`edit.fill`): Photoshop's Fill dialog as one command.
//!
//! Contents: Foreground / Background / Color / Content-Aware / Pattern / History / Black /
//! 50% Gray / White, blended with `mode` at `opacity`, optionally preserving the target's
//! transparency. The selection (or the whole canvas) is filled, as one history step ("Fill").
//! In an Indexed Color document the layer pixels stay inside the colour table: the fill colour
//! snaps to its nearest entry and opacity is a threshold at 50 % (Dissolve keeps its odds).
//! Every parameter is validated: a bad one is an error, never a panic.

use photocraft_algo::content_aware::FillOptions;
use photocraft_color::{BlendMode, ColorMode, SampleType};
use photocraft_geom::Rect;
#[cfg(test)]
use photocraft_geom::TILE_SIZE;
#[cfg(test)]
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::color_cmds::swatch_in_doc;
use crate::commands::{cmyk_param, color_param, layer_param, parse_blend};
use crate::content_sampling::{content_aware, content_aware_options};
pub use crate::pixel_fill::greyed_modes;
use crate::pixel_fill::{Blend, Source, blend_into, check_mode_available, keep_in_color_table, read_rgba, snap_black_white};
use crate::{EngineError, Result, Session};

const CMD: &str = "edit.fill";

/// Every `contents` value, in the dialog's order.
pub const CONTENTS: [&str; 9] = ["foreground", "background", "color", "contentAware", "pattern", "history", "black", "gray", "white"];

fn bad(msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: CMD.into(), msg: msg.into() }
}

/// The `contents` param; without one, `color` (the old `{"color": …}` form, foreground by default).
fn contents(p: &Value) -> Result<&str> {
    match p.get("contents") {
        None | Some(Value::Null) => Ok("color"),
        Some(Value::String(c)) => {
            CONTENTS.iter().find(|k| k.eq_ignore_ascii_case(c)).copied().ok_or_else(|| bad(format!("unknown contents `{c}` ({})", CONTENTS.join("|"))))
        }
        Some(v) => Err(bad(format!("`contents` must be a string, not {v}"))),
    }
}

fn mode(p: &Value) -> Result<BlendMode> {
    match p.get("mode") {
        None | Some(Value::Null) => Ok(BlendMode::Normal),
        Some(Value::String(m)) => parse_blend(m).filter(|m| *m != BlendMode::PassThrough).ok_or_else(|| bad(format!("unknown blend mode `{m}`"))),
        Some(v) => Err(bad(format!("`mode` must be a blend mode name, not {v}"))),
    }
}

/// Opacity in percent (0–100) → 0..1. Dissolve takes it as a whole percent, as the reference application does: a
/// scripted 50.4 % paints exactly the 50 % pattern and 50.6 % the 51 % one (#17480). Other modes keep the fraction.
fn opacity(p: &Value, mode: BlendMode) -> Result<f32> {
    match p.get("opacity") {
        None | Some(Value::Null) => Ok(1.0),
        Some(v) => {
            let o = v.as_f64().filter(|o| o.is_finite()).ok_or_else(|| bad(format!("`opacity` must be a number 0..100, not {v}")))?;
            let o = if mode == BlendMode::Dissolve { o.round() } else { o };
            Ok((o.clamp(0.0, 100.0) / 100.0) as f32)
        }
    }
}

fn flag(p: &Value, k: &str, d: bool) -> Result<bool> {
    match p.get(k) {
        None | Some(Value::Null) => Ok(d),
        Some(Value::Bool(b)) => Ok(*b),
        Some(v) => Err(bad(format!("`{k}` must be true or false, not {v}"))),
    }
}

/// Edit › Fill.
pub fn fill(s: &mut Session, p: &Value) -> Result<Value> {
    let contents = contents(p)?;
    let mode = mode(p)?;
    let opacity = opacity(p, mode)?;
    let preserve = flag(p, "preserveTransparency", false)?;
    let channel = crate::channel_cmds::is_channel_target(p);
    if crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::QuickMask {
        check_quick_mask(contents, mode, preserve)?;
    }
    let id = if channel { None } else { Some(layer_param(s, p)?) };
    let st = s.active().ok_or(EngineError::NoDocument)?;
    check_mode_available(CMD, &st.doc, mode)?;
    // A Bitmap document holds black or white only: opacity is an on/off threshold at 50 % (Dissolve keeps its odds),
    // and the filled pixels snap to black or white below (#17475). Alpha channels kept through the conversion and
    // the Quick Mask stay greyscale.
    let bitmap = st.doc.mode == ColorMode::Bitmap && !channel && !crate::commands::is_mask_target(p);
    // Indexed: every pixel is filled or left as it was, never a blend towards a colour outside the table (#17472).
    let table = indexed_table(&st.doc, p);
    let threshold = table.is_some() && mode != BlendMode::Dissolve;
    let opacity = if (bitmap || table.is_some()) && mode != BlendMode::Dissolve { if opacity >= 0.5 { 1.0 } else { 0.0 } } else { opacity };
    let doc_bounds = st.doc.bounds();
    let sel = st.doc.selection.clone();
    // With no selection a layer's pixels outside the canvas are filled too, as in the reference
    // application (#17466); masks and channels keep the canvas.
    let whole = id
        .filter(|_| !crate::commands::is_mask_target(p))
        .and_then(|id| st.doc.layer(id))
        .and_then(|l| l.surface())
        .map_or(doc_bounds, |surf| surf.content_bounds().union(&doc_bounds));
    let area = sel.as_ref().map_or(whole, |m| m.content_bounds().intersect(&doc_bounds));
    let mut out = json!({ "contents": contents });
    let restore = contents == "history";
    let source = match contents {
        // As the document takes the swatch: its gray profile's value in a Grayscale document (#11940, #17469).
        "foreground" => color_source(s, swatch_in_doc(s, s.tools.foreground), 0),
        "background" => color_source(s, swatch_in_doc(s, s.tools.background), 1),
        "color" => {
            let picked = color_param(CMD, p, "color", s.tools.foreground)?;
            // The picked inks are matched on the colour as picked; only the written value is converted.
            let rgba = swatch_in_doc(s, picked);
            match cmyk_param(CMD, p, "colorCmyk")? {
                Some(cmyk) if rgba[3] >= 1.0 => Source::Cmyk { rgba, cmyk },
                Some(_) => return Err(bad("`colorCmyk` requires an opaque color")),
                None if p.get("color").is_none_or(Value::is_null) => color_source(s, rgba, 0),
                None => match s.tools.matching_cmyk([picked[0], picked[1], picked[2]]) {
                    Some(cmyk) if rgba[3] >= 1.0 => Source::Cmyk { rgba, cmyk },
                    _ => Source::Color(rgba),
                },
            }
        }
        "black" => Source::Color([0.0, 0.0, 0.0, 1.0]),
        "gray" => Source::Color([128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, 1.0]),
        "white" => Source::Color([1.0; 4]),
        "pattern" => {
            let pat = crate::pattern_cmds::resolve_param(s, CMD, p)?;
            // Fill has no pattern phase: one a script or a recorded step carries is ignored,
            // malformed or not, and the tiles start at the canvas origin (#17468).
            let mut no_phase = p.clone();
            if let Some(o) = no_phase.as_object_mut() {
                o.remove("phase");
            }
            let (scale, angle, _, _) = crate::pattern_cmds::placement(CMD, &no_phase)?;
            // Where a pattern fill layer and a Pattern Overlay paint the pattern through the grey
            // profile (an 8- or 16-bit Grayscale document in the default grey space), so does
            // Edit › Fill (#14975).
            let space = photocraft_compose::pattern::PatternSpace::of_pixels(&st.doc);
            let tile = photocraft_compose::pattern::Tile::new_in(&pat, space).ok_or_else(|| bad("the pattern is empty or too large to paint"))?;
            out["pattern"] = json!(pat.id);
            // With a script the pattern is laid out tile by tile instead of repeated.
            if let Some(script) = script(p)? {
                out["script"] = json!(script);
                Source::Pixels(area, scripted(p, script, &tile, &pat, area)?)
            } else {
                // Photoshop's Fill uses the canvas origin.
                let place = photocraft_compose::pattern::Placement::new(Rect::EMPTY, false, (0.0, 0.0), scale, angle);
                Source::Pixels(area, photocraft_compose::pattern::render(&tile, &place, area))
            }
        }
        "history" => {
            // A History panel row `state` or a `snapshot`, else the History Brush's source.
            let source_doc = crate::history_source::paint_source(st, p, CMD)?;
            if !crate::history_source::same_mode_and_depth(st, &source_doc) {
                return Err(EngineError::Other(
                    "Fill with History needs a source of the document's colour mode and bit depth: set a matching source in the History panel".into(),
                ));
            }
            match crate::channel_cmds::read_target_surface(source_doc.as_ref(), id, p) {
                Ok(src) => Source::Pixels(area, read_rgba(src, area, "reading Fill's history source")?),
                // A pixel layer the source state lacks (a new, duplicated or flattened layer) counts as transparent
                // there, as in the reference application; the Background (after Flatten Image) takes white, not the
                // background colour (#17465). Masks and channels the source lacks stay an error.
                Err(_)
                    if let Some(lid) =
                        id.filter(|&l| crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Pixels && source_doc.layer(l).is_none()) =>
                {
                    Source::Color(if st.doc.is_background(lid) { [1.0; 4] } else { [0.0; 4] })
                }
                Err(_) => return Err(EngineError::Other("the target did not exist (as pixels, a mask or a channel) in that history state".into())),
            }
        }
        "contentAware" => {
            let sel = sel.as_ref().ok_or_else(|| EngineError::Other("Content-Aware fill needs a selection".into()))?;
            if channel || crate::commands::is_mask_target(p) {
                return Err(EngineError::Other("Content-Aware fill works on layer pixels only".into()));
            }
            let adapt = flag(p, "colorAdaptation", true)?;
            let scale = flag(p, "scaleAdaptation", false)?;
            let mirror = flag(p, "mirror", false)?;
            let rotate = flag(p, "rotationAdaptation", false)?;
            let lid = id.ok_or_else(|| EngineError::Other("no active layer".into()))?;
            let surf = st.doc.layer(lid).and_then(|l| l.surface()).ok_or_else(|| EngineError::Other("Content-Aware fill needs a pixel layer".into()))?;
            let seed = p.get("seed").and_then(Value::as_u64).unwrap_or(1);
            // The native Boolean enables quarter-turn candidates, within the existing mosaic cap.
            let rotations = if rotate { photocraft_algo::content_aware::rotation_level("full") } else { Vec::new() };
            let options = FillOptions { rotations, scale, mirror, ..content_aware_options(adapt, seed) };
            content_aware(surf, sel, doc_bounds, &options)?
        }
        _ => return Err(bad(format!("unknown contents `{contents}`"))),
    };
    // A colour filled into the Quick Mask of a Grayscale, CMYK or Lab document becomes its grey through the grey
    // profile, as the reference writes it: (200,30,30) gives 104, not the RGB weights' 81 (#17487).
    let source = match source {
        Source::Color(c) | Source::Cmyk { rgba: c, .. } if matches!(contents, "foreground" | "background" | "color") => match quick_mask_gray(s, p, c) {
            Some(g) => Source::Color(g),
            None => source,
        },
        source => source,
    };
    // One colour fills as its nearest table entry, uniform over the area, with no dither.
    let source = match (&table, source) {
        (Some(t), Source::Color(c) | Source::Cmyk { rgba: c, .. }) => Source::Color(table_color(t, c)),
        (_, source) => source,
    };
    if area.is_empty() {
        return Ok(out);
    }
    // The document's own CMYK profile converts the fill colour, like the compositor and brush.
    let cmyk = crate::brush_cmds::doc_cmyk_space(s);
    photocraft_color::convert::with_cmyk_space(cmyk.as_ref(), || {
        s.edit("Fill", |doc, _| {
            let sel = doc.selection.clone();
            let (surf, lock) = crate::channel_cmds::target_surface(doc, id, p)?;
            let pre = table.as_ref().map(|_| surf.clone());
            blend_into(surf, area, &source, sel.as_ref(), Blend { mode, opacity, keep_alpha: preserve || lock, restore, threshold })?;
            if bitmap {
                snap_black_white(surf, area, sel.as_ref())?;
            }
            // Patterns, history, Content-Aware and the other blend modes snap per pixel.
            if let (Some(t), Some(pre)) = (&table, &pre) {
                keep_in_color_table(t, pre, surf, area, preserve || lock);
            }
            Ok(())
        })
    })?;
    Ok(out)
}

/// The colour table a fill on `p`'s target must stay inside: an Indexed Color document's, when the
/// target is layer pixels (masks and channels are gray, not indexed).
fn indexed_table(doc: &photocraft_doc::Document, p: &Value) -> Option<photocraft_doc::ColorTable> {
    let pixels = crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Pixels;
    doc.color_table.clone().filter(|t| pixels && doc.mode == ColorMode::Indexed && !t.colors.is_empty())
}

/// `c`'s colour as its nearest entry of `table`, keeping `c`'s alpha: Dissolve takes it as its odds,
/// and the per-pixel table step maps what a partly transparent colour blends to.
fn table_color(table: &photocraft_doc::ColorTable, c: [f32; 4]) -> [f32; 4] {
    let mut px = [[c[0], c[1], c[2], 1.0]];
    photocraft_algo::quantize::quantize(&mut px, 1, &table.colors, photocraft_algo::quantize::Dither::None, 0.0, table.transparent.map(usize::from));
    let [[r, g, b, _]] = px;
    [r, g, b, c[3]]
}

/// The `script` param of a pattern fill: a [`SCRIPTS`](photocraft_compose::scripted_pattern::SCRIPTS) key, or none.
fn script(p: &Value) -> Result<Option<&'static str>> {
    use photocraft_compose::scripted_pattern::{SCRIPTS, script_key};
    match p.get("script") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(name)) => {
            let names = SCRIPTS.iter().map(|(k, _)| *k).collect::<Vec<_>>().join("|");
            script_key(name).map(Some).ok_or_else(|| bad(format!("unknown script `{name}` ({names})")))
        }
        Some(v) => Err(bad(format!("`script` must be a script name, not {v}"))),
    }
}

/// The scripted pattern `script` laid out over `area`, with its values from `p` (each clamped to its range, the factory
/// value when missing) and an optional whole-number `seed` for the per-tile randomness.
fn scripted(p: &Value, script: &str, tile: &photocraft_compose::pattern::Tile, pat: &photocraft_doc::pattern::Pattern, area: Rect) -> Result<Vec<[f32; 4]>> {
    use photocraft_compose::scripted_pattern::{BrickFill, Jitter, controls};
    let controls =
        controls(script, pat.width, pat.height).ok_or_else(|| bad(format!("the `{script}` script is not supported yet; only brickFill paints today")))?;
    let mut values = std::collections::HashMap::new();
    for c in &controls {
        let v = match p.get(c.key) {
            None | Some(Value::Null) => c.default,
            Some(v) => v.as_f64().filter(|v| v.is_finite()).ok_or_else(|| bad(format!("`{}` must be a number {}..{}, not {v}", c.key, c.min, c.max)))?,
        };
        values.insert(c.key, c.clamp(v));
    }
    let seed = match p.get("seed") {
        None | Some(Value::Null) => 1,
        Some(v) => v.as_u64().ok_or_else(|| bad(format!("`seed` must be a whole number, not {v}")))?,
    };
    let get = |k: &str| values.get(k).copied().unwrap_or_default();
    let jitter = Jitter { color: get("colorRandomness") as f32, brightness: get("brightnessRandomness") as f32, seed };
    let brick = BrickFill { scale: get("patternScale"), spacing: get("spacing"), offset: get("offsetBetweenRows"), angle: get("patternRotateAngle"), jitter };
    Ok(brick.render(tile, pat.width, pat.height, area))
}

/// The reference application refuses Fill on the Quick Mask with a colour-only blend mode, Preserve Transparency or
/// History contents, and leaves the channel as it was (#17489).
fn check_quick_mask(contents: &str, mode: BlendMode, preserve: bool) -> Result<()> {
    use BlendMode::*;
    if matches!(mode, Hue | Saturation | Color | Luminosity | DarkerColor | LighterColor) {
        return Err(bad(format!("{} is not available on the Quick Mask", mode.label())));
    }
    if preserve {
        return Err(bad("Preserve Transparency is not available on the Quick Mask"));
    }
    if contents == "history" {
        return Err(bad("History is not available on the Quick Mask"));
    }
    Ok(())
}

/// The grey a colour takes in the Quick Mask of an 8- or 16-bit Grayscale, CMYK or Lab document (the Grayscale
/// document's own swatch grey). None elsewhere: RGB documents keep the RGB weights, and 32-bit documents and the
/// other modes, which were not measured, keep them too.
fn quick_mask_gray(s: &Session, p: &Value, c: [f32; 4]) -> Option<[f32; 4]> {
    let doc = &s.active()?.doc;
    if crate::channel_cmds::target_of(p) != crate::channel_cmds::Target::QuickMask || doc.depth == SampleType::F32 {
        return None;
    }
    match doc.mode {
        ColorMode::Grayscale => Some(crate::color_cmds::swatch_in_doc(s, c)),
        ColorMode::Cmyk | ColorMode::Lab => crate::color_cmds::swatch_sgray(s, c),
        _ => None,
    }
}

/// A fill colour: the inks it was picked as when it was picked as CMYK (#4196), else plain sRGB.
fn color_source(s: &Session, c: [f32; 4], role: usize) -> Source {
    match s.tools.picked_role_cmyk(role) {
        Some(cmyk) if c[3] >= 1.0 => Source::Cmyk { rgba: c, cmyk },
        _ => Source::Color(c),
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod mode_by_document_tests;

#[cfg(test)]
mod pattern_phase_tests;

#[cfg(test)]
mod off_canvas_tests;

#[cfg(test)]
mod bitmap_threshold_tests;

#[cfg(test)]
mod duotone_multichannel_modes_tests;

#[cfg(test)]
mod grayscale_color_tests;

#[cfg(test)]
mod duotone_grey_value_tests;

#[cfg(test)]
#[path = "../fill_quick_mask_mode_gray_tests.rs"]
mod fill_quick_mask_mode_gray_tests;

#[cfg(test)]
#[path = "fill_dissolve_opacity_rounding_tests.rs"]
mod fill_dissolve_opacity_rounding_tests;

#[cfg(test)]
mod indexed_palette_tests;

#[cfg(test)]
#[path = "../fill_history_missing_layer_tests.rs"]
mod fill_history_missing_layer_tests;
