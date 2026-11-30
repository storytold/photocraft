//! Edit › Fill… (`edit.fill`): Photoshop's Fill dialog as one command.
//!
//! Contents: Foreground / Background / Color / Content-Aware / Pattern / History / Black /
//! 50% Gray / White, blended with `mode` at `opacity`, optionally preserving the target's
//! transparency. The selection (or the whole canvas) is filled, as one history step ("Fill").
//! In an Indexed Color document the layer pixels stay inside the colour table: the fill colour
//! snaps to its nearest entry and opacity is a threshold at 50 % (Dissolve keeps its odds).
//! Every parameter is validated: a bad one is an error, never a panic.

use photocraft_algo::content_aware::FillOptions;
use photocraft_color::{BlendMode, ColorMode};
use photocraft_geom::Rect;
#[cfg(test)]
use photocraft_geom::TILE_SIZE;
#[cfg(test)]
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::commands::{cmyk_param, color_param, layer_param, parse_blend};
use crate::content_sampling::{content_aware, content_aware_options};
pub use crate::pixel_fill::greyed_modes;
use crate::pixel_fill::{Blend, Source, blend_into, check_mode_available, keep_in_color_table, read_rgba};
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
    let id = if channel { None } else { Some(layer_param(s, p)?) };
    let st = s.active().ok_or(EngineError::NoDocument)?;
    check_mode_available(CMD, &st.doc, mode)?;
    let table = indexed_table(&st.doc, p);
    // Indexed: every pixel is filled or left as it was, never a blend towards a colour outside the table.
    let threshold = table.is_some() && mode != BlendMode::Dissolve;
    let opacity = if !threshold {
        opacity
    } else if opacity >= 0.5 {
        1.0
    } else {
        0.0
    };
    let doc_bounds = st.doc.bounds();
    let sel = st.doc.selection.clone();
    let area = sel.as_ref().map_or(doc_bounds, |m| m.content_bounds().intersect(&doc_bounds));
    let mut out = json!({ "contents": contents });
    let restore = contents == "history";
    let source = match contents {
        "foreground" => color_source(s, s.tools.foreground, 0),
        // As the document takes the swatch: its gray profile's value in a Grayscale document (#11940).
        "background" => color_source(s, crate::color_cmds::swatch_in_doc(s, s.tools.background), 1),
        "color" => {
            let rgba = color_param(CMD, p, "color", s.tools.foreground)?;
            match cmyk_param(CMD, p, "colorCmyk")? {
                Some(cmyk) if rgba[3] >= 1.0 => Source::Cmyk { rgba, cmyk },
                Some(_) => return Err(bad("`colorCmyk` requires an opaque color")),
                None if p.get("color").is_none_or(Value::is_null) => color_source(s, rgba, 0),
                None => match s.tools.matching_cmyk([rgba[0], rgba[1], rgba[2]]) {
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
            let (scale, angle, _, phase) = crate::pattern_cmds::placement(CMD, p)?;
            // Where a pattern fill layer and a Pattern Overlay paint the pattern through the grey
            // profile (an 8- or 16-bit Grayscale document in the default grey space), so does
            // Edit › Fill (#14975).
            let space = photocraft_compose::pattern::PatternSpace::of_pixels(&st.doc);
            let tile = photocraft_compose::pattern::Tile::new_in(&pat, space).ok_or_else(|| bad("the pattern is empty or too large to paint"))?;
            // Photoshop's Fill uses the canvas origin.
            let place = photocraft_compose::pattern::Placement::new(Rect::EMPTY, false, phase, scale, angle);
            out["pattern"] = json!(pat.id);
            Source::Pixels(area, photocraft_compose::pattern::render(&tile, &place, area))
        }
        "history" => {
            // A History panel row `state` or a `snapshot`, else the History Brush's source.
            let source_doc = crate::history_source::paint_source(st, p, CMD)?;
            let src = crate::channel_cmds::read_target_surface(source_doc.as_ref(), id, p)
                .map_err(|_| EngineError::Other("the target did not exist (as pixels, a mask or a channel) in that history state".into()))?;
            Source::Pixels(area, read_rgba(src, area, "reading Fill's history source")?)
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
            // Patterns, history, Content-Aware and the other blend modes snap per pixel.
            if let (Some(t), Some(pre)) = (&table, &pre) {
                keep_in_color_table(t, pre, surf, area);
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
#[path = "fill_dissolve_opacity_rounding_tests.rs"]
mod fill_dissolve_opacity_rounding_tests;

#[cfg(test)]
mod indexed_palette_tests;
