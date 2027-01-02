//! Everyday Photoshop commands that build on the core ones: Edit › Stroke, the fixed Transform
//! presets (Rotate 180°/90°, Flip), Paste Into, Reselect, Equalize, Reveal All, Layer from
//! Background, Copy/Paste Layer Style, Hide All Effects, layer-mask toggles, Rasterize variants,
//! Delete Hidden / Empty Layers, Ungroup, Hide/Show Layers, Show Only This Layer (⌥-click an eye),
//! Average and Clouds.

use std::collections::HashSet;

use photocraft_algo::selection as sel;
use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{Document, Layer, LayerContent, LayerId, LayerMask, SmartObject, SmartSource};
use photocraft_geom::Rect;
use photocraft_raster::{Surface, from_rgba_into, to_rgba};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, color_param, layer_param};
use crate::{EngineError, Result, Session};

fn has_doc(s: &Session) -> std::result::Result<(), String> {
    s.active().map(|_| ()).ok_or_else(|| "no document open".into())
}

fn active_layer(s: &Session) -> std::result::Result<&Layer, String> {
    let d = s.active().ok_or("no document open")?;
    d.active_layer.and_then(|id| d.doc.layer(id)).ok_or_else(|| "no active layer".into())
}

fn has_layer(s: &Session) -> std::result::Result<(), String> {
    active_layer(s).map(|_| ())
}

fn can_lock(s: &Session) -> std::result::Result<(), String> {
    has_layer(s)?;
    crate::cmd::table::model::layer_menu::locks_available(s)
}

fn has_pixels(s: &Session) -> std::result::Result<(), String> {
    match active_layer(s)?.content {
        LayerContent::Raster(_) => Ok(()),
        ref c => Err(format!("active layer is {} {} layer, not a pixel layer", c.article(), c.kind_name())),
    }
}

pub(super) fn has_mask(s: &Session) -> std::result::Result<(), String> {
    active_layer(s)?.mask.as_ref().map(|_| ()).ok_or_else(|| "the active layer has no layer mask".into())
}

fn has_clip_and_selection(s: &Session) -> std::result::Result<(), String> {
    paste_into_ready(s, &crate::channel_cmds::inject_target(s, "edit.pasteSpecial.pasteInto", Value::Null))
}

/// Paste Into and Paste Outside need a clipboard, a selection and an active layer that is shown
/// (#29687), and refuse a pixel or type layer copied whole, without a selection, where the
/// document would paste it as a layer (#29692). A paste into the mask or channel `p` or the
/// Channels panel targets adds no layer: it needs none and takes the pixels of any clipboard.
pub(crate) fn paste_into_ready(s: &Session, p: &Value) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    let clip = crate::edit_cmds::clip_ready(s)?;
    d.doc.selection.as_ref().ok_or("Paste Into needs a selection")?;
    let pixels = crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Pixels;
    if !pixels || crate::color_channels::target(s, p).map_err(|e| e.to_string())?.is_some() {
        return Ok(());
    }
    let layer = d.active_layer.and_then(|id| d.doc.layer(id)).ok_or("no active layer")?;
    if !layer.visible {
        return Err("the active layer is hidden".into());
    }
    // Indexed, Bitmap and Multichannel documents paste any clipboard as pixels, as plain Paste does.
    if crate::layer_copy_cmds::layered(d.doc.mode) && copied_as_layer(clip) {
        return Err("the clipboard holds a whole layer; copy with a selection instead".into());
    }
    Ok(())
}

/// Whether `clip` is one pixel or type layer that Copy took whole. Other kinds of layers and
/// several layers were not measured and can still be pasted into a selection.
fn copied_as_layer(clip: &crate::edit_cmds::Clip) -> bool {
    matches!(clip.layers.as_deref().map(|copies| copies.layers.as_slice()), Some([only]) if matches!(only.content, LayerContent::Raster(_) | LayerContent::Text(_)))
}

fn has_background(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    d.doc.background().ok_or("the document has no Background layer")?;
    background_convertible_in(d.doc.mode)
}

/// Layer from Background isn't available in Indexed, Bitmap and Multichannel documents, which
/// keep their Background (#16762).
fn background_convertible_in(mode: photocraft_color::ColorMode) -> std::result::Result<(), String> {
    use photocraft_color::ColorMode::{Bitmap, Indexed, Multichannel};
    match mode {
        Indexed => Err("Layer from Background is not available in Indexed Color mode".into()),
        Bitmap => Err("Layer from Background is not available in Bitmap mode".into()),
        Multichannel => Err("Layer from Background is not available in Multichannel mode".into()),
        _ => Ok(()),
    }
}

/// The layers a layer-style command acts on: as [`crate::layer_multi_cmds::targets`], but with
/// several layers selected only those `fits` (the Background carries no style, Clear needs one).
pub(crate) fn style_targets(s: &Session, p: &Value, fits: impl Fn(&Layer) -> bool) -> Result<Vec<LayerId>> {
    let ids = crate::layer_multi_cmds::targets(s, p)?;
    if ids.len() < 2 {
        return Ok(ids);
    }
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let ids: Vec<LayerId> = ids.into_iter().filter(|id| d.doc.layer(*id).is_some_and(|l| !d.doc.is_background(l.id) && fits(l))).collect();
    if ids.is_empty() {
        return Err(EngineError::Other("none of the selected layers can take this layer style change".into()));
    }
    Ok(ids)
}

/// A key that makes the sub-commands of one command share a single history step.
pub fn step_key(s: &Session, what: &str) -> String {
    format!("{what}#{}", s.active().map_or(0, |d| d.revision))
}

// ---------- pixel helpers ----------

/// Rewrite the active pixel layer's RGBA over the selection bounds (or the canvas). `f` gets the
/// area, the pixels, and the selection coverage per pixel; results are blended back by coverage,
/// and transparency stays locked when the layer locks it. When `p` targets an alpha channel, the
/// Quick Mask or the layer mask (`Session::execute` fills that in from the Channels panel), that
/// grayscale surface is rewritten instead, as the core filters do (#935). With `whole` the whole
/// canvas is rewritten: `f` still gets the selection coverage, and every pixel takes its result
/// in full. `stored` runs first, with the same coverage and the selection to mix its result by: when
/// it changes the surface's own channels itself and returns true, `f` does not run.
fn map_pixels_in(
    s: &mut Session,
    label: &str,
    p: &Value,
    whole: bool,
    stored: impl FnOnce(&mut Surface, Rect, &[f32], Option<&Surface>) -> bool,
    f: impl FnOnce(Rect, &mut [[f32; 4]], &[f32]),
) -> Result<Value> {
    let target = crate::channel_cmds::target_of(p);
    // An ink is a document channel, even when the empty Background is deselected.
    let id = if matches!(target, crate::channel_cmds::Target::Alpha(_))
        && p.get("layer").is_none_or(Value::is_null)
        && s.active().is_some_and(|d| d.doc.is_multichannel_inks_only() && d.doc.depth == photocraft_color::SampleType::U8)
    {
        None
    } else {
        Some(layer_param(s, p)?)
    };
    s.edit(label, |doc, _| {
        let canvas = doc.bounds();
        let selection = doc.selection.clone();
        let area = if whole { canvas } else { selection.as_ref().map_or(canvas, |m| m.content_bounds().intersect(&canvas)) };
        let (surf, lock_alpha) = if target != crate::channel_cmds::Target::Pixels {
            let Some(surf) = crate::channel_cmds::channel_surface_for_filter(doc, id, p)? else { return Ok(()) };
            (surf, false)
        } else {
            let id = id.ok_or_else(|| EngineError::Other("no active layer".into()))?;
            let locks = doc.effective_locks(id);
            let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
            if locks.pixels || locks.all {
                return Err(EngineError::Other(format!("Could not complete your request because the layer \"{}\" is locked", l.name)));
            }
            (l.surface_mut().ok_or_else(|| EngineError::Other("not a pixel layer".into()))?, locks.transparency)
        };
        if area.is_empty() {
            return Ok(());
        }
        let w = area.width() as usize;
        let count = w * area.height() as usize;
        let cover: Vec<f32> = match &selection {
            Some(m) => (0..count).map(|i| m.sample_channel(area.x0 + (i % w) as i32, area.y0 + (i / w) as i32, 0)).collect(),
            None => vec![1.0; count],
        };
        if stored(surf, area, &cover, selection.as_ref().filter(|_| !whole)) {
            surf.prune();
            return Ok(());
        }
        let fmt = surf.format();
        let n = fmt.channels();
        let mut raw = surf.read_region(area);
        let orig: Vec<[f32; 4]> = raw.chunks_exact(n).map(|p| to_rgba(&fmt, p)).collect();
        let mut px = orig.clone();
        f(area, &mut px, &cover);
        let mut enc = [0.0f32; 8];
        for (i, out) in raw.chunks_exact_mut(n).enumerate() {
            let k = if whole { 1.0 } else { cover[i] };
            if k <= 0.0 {
                continue;
            }
            let (o, p) = (orig[i], px[i]);
            let mut v = [0.0; 4];
            for c in 0..4 {
                v[c] = o[c] + (p[c] - o[c]) * k;
            }
            if lock_alpha {
                v[3] = o[3];
            }
            from_rgba_into(&fmt, v, &mut enc);
            out.copy_from_slice(&enc[..n]);
        }
        surf.write_region(area, &raw);
        surf.prune();
        Ok(())
    })?;
    Ok(Value::Null)
}

/// The effective whole-pixel Stroke width, shared by execution and ATN export.
pub(crate) fn stroke_width(p: &Value) -> usize {
    // Whole pixels, rounded up, as in Photoshop (0.5 px strokes 1 px).
    p.get("width").and_then(Value::as_f64).filter(|w| w.is_finite()).unwrap_or(1.0).clamp(1.0, 250.0).ceil() as usize
}

/// Stroke without a selection needs pixels with coverage to outline.
pub const NOTHING_TO_STROKE: &str = "There is nothing to stroke on this layer.";

/// Edit › Stroke: a band along the selection edge (or the targeted surface's opaque edge without a selection).
fn stroke(s: &mut Session, p: &Value) -> Result<Value> {
    use crate::pixel_fill::{AlphaPaint, Source};
    use photocraft_color::{BlendMode, ColorMode};

    let width = stroke_width(p);
    let color = color_param("edit.stroke", p, "color", s.tools.foreground)?;
    // A colour picked as CMYK strokes a CMYK document with the picked inks (#4196).
    let picked = if p.get("color").is_none_or(Value::is_null) { s.tools.picked_role_cmyk(0) } else { s.tools.matching_cmyk([color[0], color[1], color[2]]) };
    let (mode, alpha_paint) = match p.get("mode") {
        None | Some(Value::Null) => (BlendMode::Normal, None),
        Some(Value::String(m)) if m.eq_ignore_ascii_case("behind") => (BlendMode::Normal, Some(AlphaPaint::Behind)),
        Some(Value::String(m)) if m.eq_ignore_ascii_case("clear") => (BlendMode::Normal, Some(AlphaPaint::Clear)),
        Some(Value::String(m)) => crate::commands::parse_blend(m)
            .filter(|m| *m != BlendMode::PassThrough)
            .map(|m| (m, None))
            .ok_or_else(|| EngineError::BadParams { cmd: "edit.stroke".into(), msg: format!("unknown blend mode `{m}`") })?,
        Some(v) => return Err(EngineError::BadParams { cmd: "edit.stroke".into(), msg: format!("mode must be a blend mode name, not {v}") }),
    };
    let opacity = match p.get("opacity") {
        None | Some(Value::Null) => 1.0,
        Some(v) => {
            (v.as_f64()
                .filter(|x| x.is_finite())
                .ok_or_else(|| EngineError::BadParams { cmd: "edit.stroke".into(), msg: "opacity must be a finite number from 0 to 100".into() })?
                .clamp(0.0, 100.0)
                / 100.0) as f32
        }
    };
    let preserve = match p.get("preserveTransparency") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(v)) => *v,
        Some(_) => return Err(EngineError::BadParams { cmd: "edit.stroke".into(), msg: "preserveTransparency must be true or false".into() }),
    };
    let location = p.get("location").and_then(Value::as_str).unwrap_or("center").to_string();
    let id = layer_param(s, p)?;
    if let Some(st) = s.active() {
        crate::pixel_fill::check_mode_available("edit.stroke", &st.doc, mode)?;
        if alpha_paint.is_some() {
            if matches!(st.doc.mode, ColorMode::Indexed | ColorMode::Bitmap)
                || st.doc.is_background(id)
                || crate::channel_cmds::gray_target(p).is_some()
                || crate::color_channels::target(s, p)?.is_some()
                || !crate::channel_cmds::read_target_surface(&st.doc, Some(id), p)?.format().alpha
            {
                return Err(EngineError::BadParams { cmd: "edit.stroke".into(), msg: "Behind and Clear need a pixel layer with transparency".into() });
            }
            if preserve || st.doc.effective_locks(id).transparency {
                return Err(EngineError::BadParams {
                    cmd: "edit.stroke".into(),
                    msg: "Behind and Clear cannot change locked or preserved transparency".into(),
                });
            }
        }
    }
    // Stroke keeps its layer behavior for channel views; an explicit mask edits that mask.
    let pixels = Value::Null;
    let target = if crate::commands::is_mask_target(p) { p } else { &pixels };
    s.edit("Stroke", |doc, _| {
        let canvas = doc.bounds();
        let (w, h) = (canvas.width() as usize, canvas.height() as usize);
        let from_layer = doc.selection.is_none();
        let edge = match &doc.selection {
            Some(m) => sel::mask_from_surface(Some(m), canvas),
            None => {
                let (surf, _) = crate::channel_cmds::target_surface(doc, Some(id), target)?;
                if crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Pixels
                    && surf.format().alpha
                    && surf.default_pixel().last() == Some(&0.0)
                    && surf.covered_bounds().is_empty()
                {
                    return Err(EngineError::Other(NOTHING_TO_STROKE.into()));
                }
                let mut px = vec![[0.0f32; 4]; w * h];
                surf.read_rgba_into(canvas, &mut px);
                px.iter().map(|p| p[3]).collect()
            }
        };
        // Past the canvas nothing is selected, so the canvas edge is a selection edge like any
        // other (Select All, then Stroke › Inside, frames the canvas): stroke on a padded copy.
        let pad = width + 1;
        let (pw, ph) = (w + 2 * pad, h + 2 * pad);
        let mut padded = vec![0.0f32; pw * ph];
        for (row, src) in padded.chunks_exact_mut(pw).skip(pad).zip(edge.chunks_exact(w.max(1))) {
            if let Some(dst) = row.get_mut(pad..pad + w) {
                dst.copy_from_slice(src);
            }
        }
        // Whole-pixel bands, fully opaque: Center puts the odd pixel inside (1 px is all inside).
        let (out_px, in_px) = match location.as_str() {
            "inside" => (0, width),
            "outside" => (width, 0),
            _ => (width / 2, width.div_ceil(2)),
        };
        // A hard-edged selection strokes hard, matching Photoshop pixel for pixel on curves:
        // outside, a pixel is stroked when its centre is less than width + 1 from a selected
        // pixel's; inside, less than width + ½ from an unselected pixel's (fitted to Photoshop's
        // strokes of a 14 px circle: 6 px Outside; 3, 5 and 6 px Inside). Both give whole
        // pixels on straight edges. Soft selections keep soft edges; a layer's own partly
        // transparent edge is weighted by its alpha (#26654).
        let hard = padded.iter().all(|v| *v <= 0.0 || *v >= 1.0);
        let band: Vec<f32> = if from_layer && !hard {
            stroke_band::layer_edge_band(&padded, pad, (w, h), out_px, in_px)
        } else {
            let in_r = if hard && in_px > 0 { in_px as f32 - 0.5 } else { in_px as f32 };
            let mut outer = sel::expand(&padded, pw, ph, out_px as f32);
            let mut inner = sel::contract(&padded, pw, ph, in_r);
            if hard {
                outer.iter_mut().for_each(|v| *v = if *v > 0.0 { 1.0 } else { 0.0 });
                inner.iter_mut().for_each(|v| *v = if *v >= 1.0 { 1.0 } else { 0.0 });
            }
            outer
                .chunks_exact(pw)
                .zip(inner.chunks_exact(pw))
                .skip(pad)
                .take(h)
                .flat_map(|(o, i)| o.iter().zip(i).skip(pad).take(w).map(|(o, i)| (o - i).clamp(0.0, 1.0)))
                .collect()
        };
        let band = sel::mask_to_surface(&band, canvas);
        let (surf, lock) = crate::channel_cmds::target_surface(doc, Some(id), target)?;
        let area = band.content_bounds().intersect(&canvas);
        if !area.is_empty() {
            if let Some(paint) = alpha_paint {
                let source = match picked {
                    Some(cmyk) if color[3] >= 1.0 => Source::Cmyk { rgba: color, cmyk },
                    _ => Source::Color(color),
                };
                crate::pixel_fill::alpha_paint_into(surf, area, &source, Some(&band), paint, opacity)?;
            } else {
                crate::pixel_fill::blend_color_mask(surf, area, color, picked, &band, mode, opacity, preserve || lock)?;
            }
            surf.prune();
        }
        Ok(())
    })?;
    Ok(Value::Null)
}

/// Whether Equalize with `p` would record a smart filter under a selection. Entire Image Based On Selected Area is
/// refused there ([`equalize`]), so its dialog opens on the selected area (#30381).
pub fn equalize_needs_selected_area_only(s: &Session, p: &Value) -> Result<bool> {
    let p = crate::channel_cmds::inject_target(s, "image.adjustments.equalize", p.clone());
    Ok(s.active().is_some_and(|d| d.doc.selection.is_some()) && crate::adjust_cmds::smart_pixel_target(s, &p)?.is_some())
}

/// Histogram equalization, like Photoshop's: one CDF over the R, G and B values of
/// the selected pixels, applied to every channel. An 8-bit CMYK or Lab layer goes by its own
/// channels ([`equalize_stored`]). With a selection, `selectedAreaOnly: false`
/// applies the selection's mapping to the layer within the canvas (Photoshop's Equalize Entire
/// Image Based On Selected Area).
fn equalize(s: &mut Session, p: &Value) -> Result<Value> {
    let whole = match p.get("selectedAreaOnly") {
        None => false,
        Some(Value::Bool(only)) => !only,
        Some(_) => return Err(EngineError::BadParams { cmd: "image.adjustments.equalize".into(), msg: "selectedAreaOnly must be true or false".into() }),
    };
    // A smart filter's selection is its output mask, so it cannot also stand for "histogram from
    // the selection, applied to everything": refuse instead of quietly leaving the rest unchanged.
    if whole && equalize_needs_selected_area_only(s, p)? {
        return Err(EngineError::BadParams {
            cmd: "image.adjustments.equalize".into(),
            msg: "Equalize Entire Image Based On Selected Area is not available on a smart object yet".into(),
        });
    }
    if crate::adjust_cmds::adjust_as_smart_filter(s, "equalize", "Equalize", p)? {
        return Ok(Value::Null);
    }
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let (depth, channels) = (doc.depth, crate::channel_cmds::color_count(doc));
    // One targeted ink or Lab channel was not measured: it keeps its share of the RGB result. All of them together are the
    // composite, as in the Channels panel.
    let composite = crate::color_channels::target(s, p)?.is_none_or(|targeted| targeted.len() == channels);
    let stored = |surf: &mut Surface, area: Rect, cover: &[f32], mix: Option<&Surface>| composite && equalize_stored(surf, area, cover, mix);
    map_pixels_in(s, "Equalize", p, whole, stored, |_, px, cover| equalize_pixels(px, cover, depth))
}

/// How many stored channels [`equalize_stored`] equalizes in a surface of this format: four inks or the lightness, and only at
/// 8 bits, the depth the reference values were measured at (#30383). `None` for any other format, which keeps the RGB result.
pub(crate) fn equalized_stored_channels(fmt: &photocraft_color::PixelFormat) -> Option<usize> {
    use photocraft_color::ColorMode;
    match (fmt.mode, fmt.sample) {
        (ColorMode::Cmyk, SampleType::U8) => Some(4),
        (ColorMode::Lab, SampleType::U8) => Some(1),
        _ => None,
    }
}

/// [`equalize`] on the stored channels of `area` in an 8-bit CMYK or Lab surface, with no trip through RGB (#30383): the four
/// inks share one table, and in Lab only the lightness changes. `cover` weighs the pixels in the histogram, `mix` mixes the
/// result with the pixels before. `false`, with nothing changed, for any other colour model or depth (16 and 32 bits were
/// not measured and keep the RGB result).
pub(crate) fn equalize_stored(surf: &mut Surface, area: Rect, cover: &[f32], mix: Option<&Surface>) -> bool {
    use photocraft_color::ColorMode;
    let fmt = surf.format();
    let Some(equalized) = equalized_stored_channels(&fmt) else { return false };
    // CMYK stores ink; the table goes from dark to light.
    let tone = |v: f32| if fmt.mode == ColorMode::Cmyk { 1.0 - v } else { v };
    let raw = surf.read_region(area);
    let counted = raw.chunks_exact(fmt.channels()).zip(cover).filter(|(px, k)| **k > 0.0 && (!fmt.alpha || px.last().is_some_and(|a| *a > 0.0)));
    let Some(table) = equalize_table(counted.flat_map(|(px, _)| px.iter().take(equalized)).map(|v| tone(*v)), fmt.sample) else { return true };
    let out = crate::pixels::adjusted_channels(surf, area, mix, |channels| {
        for v in channels.iter_mut().take(equalized) {
            *v = tone(table[level(tone(*v))]);
        }
    });
    surf.write_region(area, &out);
    true
}

/// [`equalize`] on straight RGBA pixels with a coverage weight each (also run as a smart filter),
/// in a document of bit depth `depth`.
pub(crate) fn equalize_pixels(px: &mut [[f32; 4]], cover: &[f32], depth: photocraft_color::SampleType) {
    let counted = px.iter().zip(cover).filter(|(p, k)| **k > 0.0 && p[3] > 0.0);
    let Some(table) = equalize_table(counted.flat_map(|(p, _)| &p[..3]).copied(), depth) else { return };
    for v in px.iter_mut().flat_map(|p| &mut p[..3]) {
        *v = table[level(*v)];
    }
}

/// The histogram bin of a value: 256 of them at every depth (like Photoshop).
fn level(v: f32) -> usize {
    (v.clamp(0.0, 1.0) * 255.0).round() as usize
}

/// What each [`level`] becomes when the histogram of `values` is spread evenly; `None` without values.
fn equalize_table(values: impl Iterator<Item = f32>, depth: photocraft_color::SampleType) -> Option<[f32; 256]> {
    let mut hist = [0f64; 256];
    for v in values {
        hist[level(v)] += 1.0;
    }
    let total: f64 = hist.iter().sum();
    if total == 0.0 {
        return None;
    }
    let first = hist.iter().copied().find(|v| *v > 0.0).unwrap_or(0.0);
    let mut lut = [0f32; 256];
    let mut acc = 0.0;
    if depth == photocraft_color::SampleType::U8 {
        let last = hist.iter().rev().copied().find(|v| *v > 0.0).unwrap_or(0.0);
        // Stretch the distance between the centres of the first and last occupied bins.
        let span = total - (first + last) / 2.0;
        for (i, h) in hist.iter().enumerate() {
            let midpoint = acc + h / 2.0;
            lut[i] = if span > 0.0 { ((midpoint - first / 2.0) / span).clamp(0.0, 1.0) as f32 } else { i as f32 / 255.0 };
            acc += h;
        }
    } else {
        // 16 and 32 bits keep the table that maps each bin by the end of its histogram step.
        for (i, h) in hist.iter().enumerate() {
            acc += h;
            lut[i] = if total > first { ((acc - first) / (total - first)).clamp(0.0, 1.0) as f32 } else { i as f32 / 255.0 };
        }
    }
    Some(lut)
}

// ---------- transform presets ----------

/// The presets' params: like Free Transform, they follow the Channels and Layers panel target.
const TRANSFORM_TARGET: &str = r#"{"layer":id? (selects a layer or its mask; unused for document-wide alpha channels and Quick Mask),"target":"pixels"|"mask"|"vectorMask"|"quickMask"|{"channel":i}=Channels panel target (an unlinked mask, a vector mask, an alpha channel or the Quick Mask turns alone; a linked mask too with a selection or on an adjustment layer)}"#;

/// The named or active layer's vector mask when targeted, with its path's control bounds.
/// The path tools' Free Transform and `path.transform` reuse those bounds, so a flip mirrors
/// anchors and Bézier handles about the same box (#12283).
fn targeted_vector_mask(s: &Session, p: &Value) -> Result<Option<(LayerId, [f64; 4])>> {
    let explicit = p.get("target").and_then(Value::as_str) == Some("vectorMask");
    let panel = p.get("target").is_none() && s.active().is_some_and(|d| d.channel_view.target == crate::channel_cmds::ChannelTarget::VectorMask);
    if !explicit && !panel {
        return Ok(None);
    }
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let id = crate::commands::layer_param(s, p)?;
    let l = d.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    let vm = l.vector_mask.as_ref().ok_or_else(|| EngineError::Other("the layer has no vector mask".into()))?;
    let (x0, y0, x1, y1) = vm.path.control_bounds().ok_or_else(|| EngineError::Other("nothing to transform".into()))?;
    Ok(Some((id, [x0, y0, x1, y1])))
}

/// What Edit › Transform's rotations and flips say when the Background is one of several selected layers (#28315).
pub const ROTATE_LOCKED: &str = "Could not rotate because the layer is locked.";
pub const FLIP_LOCKED: &str = "Could not flip because the layer is locked.";
/// What Rotate 180° and Flip Horizontal say when a selected layer is linked to the Background (#28317).
pub const ROTATE_LINKED_LOCKED: &str = "Could not rotate because linked layers are locked.";
pub const FLIP_LINKED_LOCKED: &str = "Could not flip because linked layers are locked.";

/// The `admit` hook that refuses a rotation or flip of several selected layers with the Background among them
/// (#28315), and Rotate 180° and Flip Horizontal of a layer linked to it (#28317). `edit.transform` doesn't:
/// [`transform_preset`] hands it a list. Refused here, before a floating selection drops, so that nothing changes.
/// A named layer or a target that turns by itself runs.
pub(crate) fn admit_transform_preset(s: &Session, id: &str, p: &Value) -> Result<()> {
    if !crate::transform_cmds::PRESETS.contains(&id) {
        return Ok(());
    }
    let Some(d) = s.active() else { return Ok(()) };
    let p = &crate::channel_cmds::inject_target(s, id, p.clone());
    // Params or a target the command can't take fail as they do in the command.
    if crate::commands::explicit_layer(s, p)?.is_some()
        || !matches!(targeted_vector_mask(s, p), Ok(None))
        || !matches!(crate::transform_cmds::selection_lone_target(d, None, p), Ok(None))
    {
        return Ok(());
    }
    let ids = crate::transform_cmds::selection_targets(d);
    let background = crate::transform_cmds::background_among(&d.doc, &ids).is_some();
    // The other three entries were not measured with a linked Background and still turn the layer alone.
    let message = match id {
        "edit.transform.flipHorizontal" | "edit.transform.flipVertical" if background => FLIP_LOCKED,
        _ if background => ROTATE_LOCKED,
        "edit.transform.rotate180" if crate::transform_cmds::linked_background(&d.doc, &ids).is_some() => ROTATE_LINKED_LOCKED,
        "edit.transform.flipHorizontal" if crate::transform_cmds::linked_background(&d.doc, &ids).is_some() => FLIP_LINKED_LOCKED,
        _ => return Ok(()),
    };
    Err(EngineError::Other(message.into()))
}

/// Flips and turns about the centre of the box Free Transform would open: with a selection
/// limiting the transform it is the selection's own bounds, as in Photoshop, so Select All
/// mirrors across the canvas (#6928); otherwise the content's bounds.
fn transform_preset(s: &mut Session, p: &Value, kind: &str) -> Result<Value> {
    let place = crate::edit_cmds::next_transform_place(s);
    // A targeted vector mask turns its own path, not the layer's pixels (and whether or not the
    // mask is linked): reuse `path.transform` for its geometry and History step.
    if let Some((id, [x0, y0, x1, y1])) = targeted_vector_mask(s, p)? {
        let (sx, sy) = (x0 + x1, y0 + y1);
        let (cx, cy) = (sx / 2.0, sy / 2.0);
        let m: [f64; 6] = match kind {
            "rotate180" => [-1.0, 0.0, 0.0, -1.0, sx, sy],
            "rotate90Cw" => [0.0, 1.0, -1.0, 0.0, cx + cy, cy - cx],
            "rotate90Ccw" => [0.0, -1.0, 1.0, 0.0, cx - cy, cx + cy],
            "flipHorizontal" => [-1.0, 0.0, 0.0, 1.0, sx, 0.0],
            _ => [1.0, 0.0, 0.0, -1.0, 0.0, sy],
        };
        return s.execute("path.transform", json!({"name": "layer", "layer": id.0, "vectorMask": true, "matrix": m}));
    }
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let explicit = if crate::channel_cmds::is_channel_target(p) { None } else { crate::commands::explicit_layer(s, p)? };
    // A targeted alpha channel, the Quick Mask or an unlinked layer mask turns by itself (#2835).
    let (b, mut params, centre) = match crate::transform_cmds::selection_lone_target(d, explicit, p)? {
        Some(surf) => {
            let mut params = json!({"target": p.get("target")});
            if let Some(id) = explicit {
                params["layer"] = json!(id.0);
            }
            (crate::transform_cmds::target_frame(&d.doc, surf), params, None)
        }
        None => {
            let ids = explicit.map_or_else(|| crate::transform_cmds::selection_targets(d), |id| vec![id]);
            let bounds = crate::transform_cmds::transform_frame_of(&d.doc, &ids);
            let params = match explicit {
                Some(id) => json!({"layer": id.0}),
                None => json!({"layers": ids.iter().map(|id| id.0).collect::<Vec<_>>()}),
            };
            // A lone point type layer moves by its matrix, not by pixels: it turns about the exact
            // centre of its text box, so a preset repeated on it comes back to where it began (#20036).
            let centre = crate::transform_cmds::lone_point_type_centre(&d.doc, &ids);
            (bounds, params, centre)
        }
    };
    if b.is_empty() {
        return Err(EngineError::Other("nothing to transform".into()));
    }
    // Integer offsets keep these exact pixel permutations on the grid (nearest sampling).
    let (cx, cy) = centre.unwrap_or(((b.x0 + b.x1) as f64 / 2.0, (b.y0 + b.y1) as f64 / 2.0));
    let (sx, sy) = (cx * 2.0, cy * 2.0);
    let snap = |v: f64| if centre.is_none() { v.round() } else { v };
    let m: [f64; 6] = match kind {
        "rotate180" => [-1.0, 0.0, 0.0, -1.0, sx, sy],
        "rotate90Cw" => [0.0, 1.0, -1.0, 0.0, snap(cx + cy), snap(cy - cx)],
        "rotate90Ccw" => [0.0, -1.0, 1.0, 0.0, snap(cx - cy), snap(cx + cy)],
        "flipHorizontal" => [-1.0, 0.0, 0.0, 1.0, sx, 0.0],
        _ => [1.0, 0.0, 0.0, -1.0, 0.0, sy],
    };
    params["matrix"] = json!(m);
    params["interpolation"] = json!("nearest");
    // Layers take the command's name; a mask, channel or Quick Mask target keeps "Free Transform"
    // (the reference's names there are not measured, #17898).
    if crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Pixels {
        use crate::transform_cmds::{FLIP_HORIZONTAL, FLIP_VERTICAL, ROTATE};
        params["stepName"] = json!(match kind {
            "flipHorizontal" => FLIP_HORIZONTAL,
            "flipVertical" => FLIP_VERTICAL,
            _ => ROTATE,
        });
        let turned = s.execute("edit.transform", params.clone())?;
        // Again would take a targeted colour channel for the whole layer.
        if matches!(crate::color_channels::target(s, p), Ok(None)) {
            crate::edit_cmds::remember_preset_transform(s, place, format!("edit.transform.{kind}"), params);
        }
        return Ok(turned);
    }
    s.execute("edit.transform", params)
}

// ---------- selection / clipboard ----------

fn reselect_target(s: &Session) -> Option<photocraft_raster::Surface> {
    let d = s.active()?;
    if d.doc.selection.is_some() {
        return None;
    }
    (0..d.history.past_len()).rev().find_map(|i| d.history.state(i).and_then(|doc| doc.selection.clone()))
}

fn can_reselect(s: &Session) -> std::result::Result<(), String> {
    has_doc(s)?;
    reselect_target(s).map(|_| ()).ok_or_else(|| "there is no selection to restore".into())
}

/// Edit › Paste Special › Paste Into (or Outside): the clipboard centred on the selection and kept
/// on the canvas like a paste, as a new layer masked to the selection (or its inverse), or into the
/// targeted mask or channel. One history step.
fn paste_into(s: &mut Session, p: &Value, outside: bool) -> Result<Value> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let selection = d.doc.selection.clone().ok_or(EngineError::Other("Paste Into needs a selection".into()))?;
    let canvas = d.doc.bounds();
    let b = selection.content_bounds();
    // Where the paste shows: the selection, or everything but it (default reveal, the
    // selection's area inverted).
    let limit = if outside {
        let area = b.intersect(&canvas);
        let inv: Vec<f32> = sel::mask_from_surface(Some(&selection), area).iter().map(|v| 1.0 - v).collect();
        let mut m = photocraft_raster::Surface::with_default(photocraft_color::PixelFormat::GRAY8, &[1.0]);
        m.write_region(area, &inv);
        m
    } else {
        selection
    };
    let label = if outside { "Paste Outside" } else { "Paste Into" };
    // Centred on the selection, even where that runs off the canvas; a new layer's pixels are kept
    // on it below.
    let mut params = json!({"center": [(b.x0 + b.x1) as f64 / 2.0, (b.y0 + b.y1) as f64 / 2.0], "clampToCanvas": false});
    if let Some(c) = p.get("center") {
        params["center"] = c.clone();
    }
    if let Some(colors) = crate::color_channels::target(s, p)?
        .filter(|c| c.len() > 1 || p.get("target").is_some() || s.clipboard.as_ref().is_some_and(|clip| clip.components.is_some()))
    {
        params["target"] = colors.params();
        if let Some(layer) = p.get("layer") {
            params["layer"] = layer.clone();
        }
        return crate::channel_clip::paste_colors(s, &params, colors, false, Some(&limit), label);
    }
    // A targeted colour channel (#2307): the paste goes into it, only where `limit` allows.
    if let Some(k) = crate::channel_clip::paste_color_target(s, p) {
        return crate::channel_clip::paste(s, &params, k, false, Some(&limit), label);
    }
    if crate::channel_cmds::target_of(p) != crate::channel_cmds::Target::Pixels {
        // A targeted mask or channel (#1035): the paste goes into it, only where `limit` allows.
        params["target"] = p.get("target").cloned().unwrap_or_default();
        return crate::edit_cmds::paste_to_target(s, &params, false, Some(&limit), label);
    }
    // The pasted layer lands beside the active one, inside its group, and a Lock-All group refuses
    // its layer mask: refuse before pasting rather than leave an unmasked paste behind.
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let group = d.active_layer.and_then(|a| d.doc.path_of(a)).and_then(|p| d.doc.layer_at(p.split_last()?.1).map(|g| g.id));
    if let Some(g) = group {
        crate::commands::check_all_unlocked(&d.doc, g)?;
    }
    // Other whole copied layers are pasted by `paste_layers`; their step stays "Paste" (#29650).
    // Where one whole pixel or type layer would be pasted so, it is refused before this
    // (`paste_into_ready`, #29692).
    let whole_layers =
        s.clipboard.as_ref().is_some_and(crate::edit_cmds::placed_as_layers) && s.active().is_some_and(|d| crate::layer_copy_cmds::layered(d.doc.mode));
    // The new layer's pixels stay on the canvas, as a paste's do (#29682). Not around an explicit
    // `center` or in a document with artboards, where `edit.paste` would move them between boards.
    if p.get("center").is_none()
        && !d.doc.has_artboards()
        && let Some(params) = params.as_object_mut()
    {
        params.remove("clampToCanvas");
    }
    let key = step_key(s, "pasteInto");
    params["coalesce"] = json!(key);
    params["target"] = json!("pixels");
    let r = s.execute("edit.paste", params)?;
    let id = layer_param(s, &Value::Null)?;
    s.execute("layer.layerMask.revealAll", json!({"layer": id.0, "coalesce": key}))?;
    s.coalesce_request = Some(key);
    let r2 = s.edit(label, |doc, _| {
        let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
        l.mask = Some(LayerMask { surface: limit, linked: false, ..LayerMask::reveal_all() });
        Ok(())
    });
    s.coalesce_request = None;
    // Three revisions: `Session::dispatch` reports what the whole command changed, so only where
    // the masked paste draws is recomposited (#2901).
    r2?;
    // The one step keeps the name of its first edit, the paste's: name it after the command (#29685),
    // but whole layers "Paste": which name the reference gives them here is not measured (#29650).
    if let Some(st) = s.active_mut() {
        st.history.set_current_label(if whole_layers { "Paste" } else { label });
    }
    Ok(r)
}

fn reveal_all_enabled(s: &Session) -> std::result::Result<(), String> {
    let doc = &s.active().ok_or("no document open")?.doc;
    if doc.layers.len() == 1 && doc.background().is_some() {
        return Err("the Background is the only layer".into());
    }
    Ok(())
}

/// The canvas grown to every layer's pixels: Image › Reveal All's new canvas, and what the Crop
/// tool shows while a frame is edited.
pub fn reveal_all_bounds(doc: &Document) -> Rect {
    let canvas = doc.bounds();
    doc.walk().into_iter().filter_map(|(_, _, l)| l.surface().map(|s| visible_bounds(s, canvas))).fold(canvas, |a, b| a.union(&b))
}

/// Bounds of `s`'s pixels outside `canvas` with alpha > 0, as Photoshop's layer bounds (#9379):
/// the Eraser only clears alpha, so an erased pixel keeps its colour bytes and `content_bounds`
/// counts it. Pixels inside `canvas` can't grow the result and aren't read.
fn visible_bounds(s: &photocraft_raster::Surface, canvas: Rect) -> Rect {
    use rayon::prelude::*;
    let fmt = s.format();
    if !fmt.alpha || s.default_pixel().last().is_none_or(|a| *a > 0.0) {
        return s.content_bounds();
    }
    let (n, bpp, side) = (fmt.channels(), fmt.bytes_per_pixel(), photocraft_geom::TILE_SIZE);
    let tiles: Vec<_> = s.tiles().filter(|(c, _)| !canvas.contains_rect(&c.rect())).collect();
    let tile_bounds = |o: Rect, bytes: &[u8]| {
        let mut out = Rect::EMPTY;
        for (ly, row) in bytes.chunks_exact(bpp * side as usize).enumerate() {
            let y = o.y0.saturating_add(ly as i32);
            let on_canvas = (canvas.y0..canvas.y1).contains(&y);
            let visible = |lx: &i32| {
                let x = o.x0.saturating_add(*lx);
                !(on_canvas && (canvas.x0..canvas.x1).contains(&x))
                    && row.get(*lx as usize * bpp..).is_some_and(|px| photocraft_color::read_sample(px, fmt.sample, n - 1) > 0.0)
            };
            let Some(first) = (0..side).find(visible) else { continue };
            let last = (first..side).rfind(visible).unwrap_or(first);
            out = out.union(&Rect::new(o.x0.saturating_add(first), y, o.x0.saturating_add(last).saturating_add(1), y.saturating_add(1)));
        }
        out
    };
    tiles.par_iter().map(|(c, t)| tile_bounds(c.rect(), &t.bytes())).reduce(|| Rect::EMPTY, |a, b| a.union(&b))
}

// ---------- layers ----------

fn layer_from_background(s: &mut Session, p: &Value) -> Result<Value> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    if d.doc.background().is_none() && p.get("ifPresent").and_then(Value::as_bool) == Some(true) {
        return Ok(json!({"layer": null}));
    }
    // `ifPresent` skips the precondition, so the mode is checked here too.
    background_convertible_in(d.doc.mode).map_err(EngineError::Other)?;
    // `select: false`: the targeted layer stays targeted, as when a Photoshop action's `set`
    // names the Background while another layer is selected.
    let select = p.get("select").and_then(Value::as_bool).unwrap_or(true);
    // `show: false`: an action's `set` step on the Background replays the conversion and keeps
    // its visibility, like the implicit conversions.
    let show = p.get("show").and_then(Value::as_bool).unwrap_or(true);
    // The New Layer dialog's values (#14819), checked before anything changes.
    let opts = background_layer_options(p)?;
    // The modes the New Layer dialog greys are refused, as `layer.new.layer` refuses them.
    if let Some(mode) = opts.mode {
        crate::pixel_fill::check_layer_mode_available("layer.new.layerFromBackground", &d.doc, mode)?;
    }
    // The reference names the state "Make Layer" however the command runs (#16760).
    let selection_before = d.selection().to_vec();
    let solo_before = solo_before_step(s);
    let (old_id, id) = s.edit("Make Layer", |doc, active| {
        let bg = doc.background().ok_or(EngineError::Other("the document has no Background layer".into()))?;
        // An empty Name gets the default name, as in the dialog.
        let (old_id, name) = (bg.id, opts.name.clone().unwrap_or_else(|| lowest_free_layer_name(doc, bg.id)));
        let clear_artboard = is_transparent_index(doc);
        // The name is read before the layer is unlocked, from the other layers' names.
        let l = doc.background_mut().ok_or(EngineError::Other("the document has no Background layer".into()))?;
        unlock_background(l);
        if clear_artboard {
            l.locks.artboard = false;
        }
        // The explicit conversion makes a different layer for the History Brush (#12621): a new id.
        // The implicit conversions (`background_to_layer`) keep the id.
        let id = LayerId::fresh();
        l.id = id;
        l.name = name;
        if let Some(mode) = opts.mode {
            l.blend = mode;
        }
        if let Some(opacity) = opts.opacity {
            l.opacity = opacity;
        }
        if let Some(label) = opts.label {
            l.label = label;
        }
        // Only this explicit conversion shows a hidden Background, as in the reference
        // application; implicit ones through `background_to_layer` keep its visibility.
        if show {
            l.visible = true;
        }
        if select || active.is_none() || *active == Some(old_id) {
            *active = Some(id);
        }
        retarget_layer_refs(doc, old_id, id);
        // The same layer under a new id (#32202).
        let first_id = doc.first_ids.get(&old_id).copied().unwrap_or(old_id);
        doc.first_ids.insert(id, first_id);
        Ok((old_id, id))
    })?;
    retarget_show_only_in_step(s, solo_before, old_id, id);
    // The selection and the history state's target move to the new id in the same step.
    let ids = if select { vec![id] } else { selection_before.iter().map(|&l| if l == old_id { id } else { l }).collect() };
    let active = (select || s.active().is_some_and(|st| st.active_layer == Some(id))).then_some(id);
    crate::layer_multi_cmds::reselect(s, ids, active);
    if let Some(st) = s.active_mut() {
        st.former_background = Some(old_id);
        st.layer_from_background = Some(id);
    }
    Ok(json!({"layer": id.0}))
}

/// What `layer_from_background` refuses before it changes anything, for `Session::precheck`: the colour mode
/// (checked there because `ifPresent` skips the precondition) and the New Layer dialog's values with a greyed
/// mode (#14819). Nothing to check with `ifPresent` and no Background, or with no document (the precondition
/// refuses that).
pub(crate) fn precheck_layer_from_background(s: &Session, p: &Value) -> Result<()> {
    let Some(d) = s.active() else { return Ok(()) };
    if d.doc.background().is_none() && p.get("ifPresent").and_then(Value::as_bool) == Some(true) {
        return Ok(());
    }
    background_convertible_in(d.doc.mode).map_err(EngineError::Other)?;
    if let Some(mode) = background_layer_options(p)?.mode {
        crate::pixel_fill::check_layer_mode_available("layer.new.layerFromBackground", &d.doc, mode)?;
    }
    Ok(())
}

/// The `mode` of `layer.new.layerFromBackground`'s params `p` that the desktop app asks about with the reduced New
/// Layer dialog (Mode Normal, the other values kept) instead of converting, as the reference application shows it
/// for a mode greyed in `doc` (#18167). Measured in Grayscale and Lab documents only; elsewhere (and headless, where
/// nothing can ask) the command refuses a greyed mode with an error naming it.
pub fn layer_from_background_greyed_mode(doc: &Document, p: &Value) -> Option<photocraft_doc::BlendMode> {
    use photocraft_color::ColorMode::{Grayscale, Lab};
    if !matches!(doc.mode, Grayscale | Lab) {
        return None;
    }
    // Params the command refuses anyway (a bad colour, an unknown mode) are left to its error.
    let mode = background_layer_options(p).ok()?.mode?;
    crate::new_layer::greyed_modes(doc).contains(&mode).then_some(mode)
}

fn bad_from_background(msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: "layer.new.layerFromBackground".into(), msg: msg.into() }
}

/// The New Layer dialog's values `layer.new.layerFromBackground` takes (#14819), with the names, values and
/// ranges of `layer.new.layer`. `None`: the param is missing or null, and the layer keeps today's default.
struct BackgroundLayerOptions {
    name: Option<String>,
    label: Option<photocraft_doc::LabelColor>,
    mode: Option<photocraft_doc::BlendMode>,
    opacity: Option<f32>,
}

fn background_layer_options(p: &Value) -> Result<BackgroundLayerOptions> {
    let given = |k: &str| p.get(k).filter(|v| !v.is_null());
    let name = match given("name") {
        None => None,
        Some(v) => {
            Some(v.as_str().ok_or_else(|| bad_from_background("`name` must be a string"))?.trim_matches(' ')).filter(|n| !n.is_empty()).map(str::to_string)
        }
    };
    let label = match given("color") {
        None => None,
        Some(v) => Some(
            v.as_str()
                .and_then(photocraft_doc::LabelColor::from_id)
                .ok_or_else(|| bad_from_background(format!("`color` must be a layer color id, not {v}")))?,
        ),
    };
    let mode = match given("mode") {
        None => None,
        Some(v) => {
            let name = v.as_str().ok_or_else(|| bad_from_background("`mode` must be a blend mode name"))?;
            Some(
                crate::commands::parse_blend(name)
                    .filter(|m| *m != photocraft_doc::BlendMode::PassThrough)
                    .ok_or_else(|| bad_from_background(format!("unknown layer blend mode `{name}`")))?,
            )
        }
    };
    let opacity = match given("opacity") {
        None => None,
        Some(v) => {
            Some(v.as_f64().filter(|o| o.is_finite()).ok_or_else(|| bad_from_background("`opacity` must be a number from 0 to 1"))?.clamp(0.0, 1.0) as f32)
        }
    };
    Ok(BackgroundLayerOptions { name, label, mode, opacity })
}

/// The name Layer from Background gives `doc`'s Background without a `name`: the New Layer dialog's prefill (#14819).
/// Without a Background every top-level name counts.
pub fn layer_from_background_name(doc: &Document) -> String {
    lowest_free_layer_name(doc, doc.background().map_or(LayerId(u64::MAX), |bg| bg.id))
}

/// The name `layer_from_background` gives the converted Background: "Layer N" with the lowest N of
/// 0 or more that no other top-level layer is named (#14821). `Document::next_layer_name` counts
/// from 1, so this is the 0-based variant the issue measures; it lives next to the command because
/// the rule is the command's alone - the other callers of `unlock_background` /
/// `background_to_layer` (an edit the Background can't take, artboards, the crop) keep naming the
/// layer "Layer 0" as today.
///
/// Only top-level names count, and they are compared exactly: whether a name inside a group, or a
/// name written with other capitals ("LAYER 1"), blocks a number is not measured in #14821 (asked
/// on the issue), so the search stays with the measured cases.
fn lowest_free_layer_name(doc: &Document, renamed: LayerId) -> String {
    let taken: std::collections::HashSet<&str> = doc.layers.iter().filter(|l| l.id != renamed).map(|l| l.name.as_str()).collect();
    // At most `taken.len() + 1` names from 0 are needed, so the search always succeeds.
    (0..=taken.len()).map(|n| format!("Layer {n}")).find(|n| !taken.contains(n.as_str())).unwrap_or_else(|| "Layer".to_string())
}

/// Points the layer comps, variables and slices that named layer `from` at `to`.
pub(crate) fn retarget_layer_refs(doc: &mut Document, from: LayerId, to: LayerId) {
    for comp in doc.layer_comps.iter_mut().chain(doc.last_document_state.as_mut()) {
        comp.states.iter_mut().filter(|state| state.layer == from).for_each(|state| state.layer = to);
    }
    doc.variables.defs.iter_mut().filter(|def| def.layer == from).for_each(|def| def.layer = to);
    doc.slices.list.iter_mut().filter(|slice| slice.layer == Some(from)).for_each(|slice| slice.layer = Some(to));
    crate::smart_cmds::mockup::retarget_inputs(doc, from, to);
}

/// Points the saved ⌥-click solo state (the layer shown alone and the visibilities from before) at `to` where it
/// named layer `from`, so the next ⌥-click on the converted layer still restores them.
pub(crate) fn retarget_show_only(st: &mut crate::doc_state::DocState, from: LayerId, to: LayerId) {
    if let Some((solo, rows)) = st.show_only.as_mut() {
        if *solo == from {
            *solo = to;
        }
        rows.iter_mut().filter(|(layer, _)| *layer == from).for_each(|(layer, _)| *layer = to);
    }
}

/// The history state the next step starts from and the saved solo state then, for [`retarget_show_only_in_step`].
pub(crate) fn solo_before_step(s: &Session) -> Option<(u64, Option<crate::doc_state::ShowOnly>)> {
    let st = s.active()?;
    Some((st.history.row_id(st.history.past_len())?, st.show_only.clone()))
}

/// [`retarget_show_only`] for a step that has just run, kept with it: undoing the step brings back the solo state
/// from before (naming the layer's old id, which undo restores), and redoing it brings back the retargeted one. The
/// state is view state outside history, so without this an undo leaves it naming an id the document no longer has.
/// The entries of steps history no longer holds are dropped.
pub(crate) fn retarget_show_only_in_step(s: &mut Session, before: Option<(u64, Option<crate::doc_state::ShowOnly>)>, from: LayerId, to: LayerId) {
    let Some(st) = s.active_mut() else { return };
    retarget_show_only(st, from, to);
    // Kept even when no solo state changed: a solo made after the step names the new id, which undo must rename back.
    let Some((start, saved)) = before else { return };
    let Some(end) = st.history.row_id(st.history.past_len()) else { return };
    let history = &st.history;
    let held: std::collections::HashSet<_> = history.kept_ids().collect();
    st.undo_show_only.retain(|kept| kept.end != end && held.contains(&kept.start) && held.contains(&kept.end));
    let shown_before = history.state_doc(start, &st.doc).and_then(|doc| doc.layer(from).map(|l| l.visible));
    let shown = (shown_before, st.doc.layer(to).map(|l| l.visible));
    let after = st.show_only.clone();
    st.undo_show_only.push(crate::doc_state::SoloStep { start, end, before: saved, after, from, to, shown });
}

/// Undo or redo of a retargeting step with layer visibility changes not undoable: a visibility the renamed layer got
/// after the step (not recorded, so not undone) is kept under the id the state `d` brings back. `left` is the state
/// left, `st.history` already stands at the new one; the step's own visibility change is still undone and redone.
pub(crate) fn carry_renamed_visibility(st: &crate::doc_state::DocState, d: &mut std::sync::Arc<Document>, left: Option<u64>, undo: bool) {
    let (Some(left), Some(id)) = (left, st.history.row_id(st.history.past_len())) else { return };
    let (start, end) = if undo { (id, left) } else { (left, id) };
    let Some(step) = st.undo_show_only.iter().find(|step| step.start == start && step.end == end) else { return };
    let (live_id, live_shown, restored_id) = if undo { (step.to, step.shown.1, step.from) } else { (step.from, step.shown.0, step.to) };
    let Some(live) = st.doc.layer(live_id).map(|l| l.visible) else { return };
    if Some(live) == live_shown || d.layer(restored_id).is_none_or(|l| l.visible == live) {
        return;
    }
    if let Some(l) = std::sync::Arc::make_mut(d).layer_mut(restored_id) {
        l.visible = live;
    }
}

/// Undo just left the state `left` for the current one: when that undid a retargeting step, the saved solo state
/// names the layer's old id again. The state the step left is put back as it was; a solo made since (view state, so
/// not undone with the step) is kept, with the new id in it named by the old one.
pub(crate) fn restore_show_only_after_undo(st: &mut crate::doc_state::DocState, left: Option<u64>) {
    let Some(left) = left else { return };
    let Some(id) = st.history.row_id(st.history.past_len()) else { return };
    let Some(step) = st.undo_show_only.iter().find(|step| step.start == id && step.end == left).cloned() else { return };
    if st.show_only == step.after {
        st.show_only = step.before;
    } else {
        retarget_show_only(st, step.to, step.from);
    }
}

/// Redo just left the state `left` for the current one: when that redid a retargeting step, the saved solo state
/// names the new id again. The state from before the step is replaced by the one it left; a solo made since is kept,
/// with the old id in it named by the new one.
pub(crate) fn restore_show_only_after_redo(st: &mut crate::doc_state::DocState, left: Option<u64>) {
    let Some(left) = left else { return };
    let Some(id) = st.history.row_id(st.history.past_len()) else { return };
    let Some(step) = st.undo_show_only.iter().find(|step| step.start == left && step.end == id).cloned() else { return };
    if st.show_only == step.before {
        st.show_only = step.after;
    } else {
        retarget_show_only(st, step.from, step.to);
    }
}

pub(crate) fn unlock_background(l: &mut Layer) {
    l.name = "Layer 0".into();
    l.locks.transparency = false;
    l.locks.position = false;
}

/// Whether `layer`'s raster surface has any non-opaque pixel within `canvas` (read directly from tiles).
pub(crate) fn layer_has_clear_pixels(layer: &Layer, canvas: photocraft_geom::Rect) -> bool {
    let Some(surf) = layer.surface() else { return false };
    let fmt = surf.format();
    let Some(alpha_channel) = fmt.channels().checked_sub(1).filter(|_| fmt.alpha) else { return false };
    if canvas.is_empty() {
        return false;
    }
    let stride = fmt.channels() * fmt.sample.bytes();
    let is_clear = |px: &[u8]| photocraft_color::read_sample(px, fmt.sample, alpha_channel) < 1.0;
    let default_clear = surf.default_pixel().last().is_some_and(|&alpha| alpha < 1.0);
    canvas.tiles().any(|tc| {
        let tr = tc.rect().intersect(&canvas);
        match surf.tile(tc) {
            None => default_clear,
            Some(tile) => {
                let bytes = tile.bytes();
                (tr.y0..tr.y1).any(|y| {
                    let start = ((y - tc.rect().y0) as usize * photocraft_geom::TILE_SIZE as usize + (tr.x0 - tc.rect().x0) as usize) * stride;
                    let len = tr.width() as usize * stride;
                    bytes.get(start..start + len).is_some_and(|row| row.chunks_exact(stride).any(is_clear))
                })
            }
        }
    })
}

/// A transparent Exact Index document: its layer's Prevent Auto-Nesting lock is an Indexed-only
/// Background trait, so it goes with them (an RGB Background keeps one it was given itself).
/// A Background whose pixels were cleared via Color Table also counts as transparent, while a
/// fully opaque image with an unused transparent entry stays on the Background path.
///
/// The one predicate for the engine, the Eraser and the Layers panel: the Background has the artboard lock
/// (the conversion sets it) or holds a clear pixel, which reads every pixel of an opaque one.
pub fn is_transparent_index(doc: &photocraft_doc::Document) -> bool {
    doc.mode == photocraft_color::ColorMode::Indexed
        && doc.color_table.as_ref().is_some_and(|table| table.transparent.is_some())
        && doc.background().is_some_and(|layer| layer.locks.artboard || layer_has_clear_pixels(layer, doc.bounds()))
}

/// Before `id` gets a layer mask: the Background can't have one, so it becomes a normal layer
/// first ("Layer 0"), as when adding a mask to it in Photoshop. Other layers are left alone.
pub fn background_to_layer_for_mask(doc: &mut photocraft_doc::Document, id: photocraft_doc::LayerId) {
    background_to_layer(doc, id);
}

/// If `id` is the Background ([`photocraft_doc::Document::background`], whatever its name), turns
/// it into a normal layer ("Layer 0"), as Photoshop does before an edit the Background can't
/// take (moving, transforming, exposing transparency, a style). Other layers are left alone.
pub fn background_to_layer(doc: &mut photocraft_doc::Document, id: photocraft_doc::LayerId) {
    // The pixel scan only where the Background is the target.
    let clear_artboard = doc.background().is_some_and(|l| l.id == id) && is_transparent_index(doc);
    if let Some(l) = doc.background_mut().filter(|l| l.id == id) {
        unlock_background(l);
        if clear_artboard {
            l.locks.artboard = false;
        }
    }
}

fn toggle_mask(s: &mut Session, p: &Value, key: &str) -> Result<Value> {
    let id = layer_param(s, p)?;
    // The step is named by the way it goes, as in Photoshop: a call that says the direction (the Layers panel's
    // ⇧-click and chain, #16786) by that, a plain toggle (Layer › Layer Mask) by what it does to the mask (#30529).
    let to = p.get(key).and_then(Value::as_bool).or_else(|| {
        let m = s.active()?.doc.layer(id)?.mask.as_ref()?;
        Some(!if key == "enabled" { m.enabled } else { m.linked })
    });
    let label = match (key, to) {
        ("enabled", Some(true)) => "Enable Layer Mask",
        ("enabled", Some(false)) => "Disable Layer Mask",
        ("enabled", None) => "Enable/Disable Layer Mask",
        (_, Some(true)) => "Link Mask",
        (_, Some(false)) => "Unlink Mask",
        (_, None) => "Link/Unlink Layer Mask",
    };
    let v = s.edit(label, |doc, _| {
        // Disabling or enabling the mask of a Pattern Fill leaves its tiles where they are (#19912).
        let anchor = crate::pattern_cmds::fill_anchor(doc, id);
        let m = doc.layer_mut(id).and_then(|l| l.mask.as_mut()).ok_or(EngineError::Other("the layer has no layer mask".into()))?;
        let slot = if key == "enabled" { &mut m.enabled } else { &mut m.linked };
        *slot = to.unwrap_or(!*slot);
        let v = *slot;
        crate::pattern_cmds::keep_tiles_in_place(doc, id, anchor);
        Ok(v)
    })?;
    Ok(json!({ key: v }))
}

fn set_all_effects(s: &mut Session, enabled: bool) -> Result<Value> {
    s.edit(if enabled { "Show All Effects" } else { "Hide All Effects" }, |doc, _| {
        fn rec(ls: &mut [Layer], on: bool) {
            for l in ls {
                if !l.effects.items.is_empty() {
                    l.effects.enabled = on;
                }
                if let Some(ch) = l.children_mut() {
                    rec(ch, on);
                }
            }
        }
        rec(&mut doc.layers, enabled);
        doc.effects_hidden = !enabled;
        Ok(())
    })?;
    Ok(Value::Null)
}

/// Layer › Delete › Hidden Layers.
fn delete_hidden_layers(s: &mut Session) -> Result<Value> {
    let next = s.active().and_then(|st| active_after_delete(st, &hidden_layers(&st.doc)));
    delete_where(s, "Delete Hidden Layers", hidden_layers, LastLayer::Refuse, next)
}

/// The layer that becomes active when the active one goes with the layers `gone` (#30500): a selected layer that
/// stays, else any layer that stays; of several, the nearest one below it in the Layers panel, else above it.
/// A layer that is not selected and is inside a collapsed group that did not hold the active one is passed over.
fn active_after_delete(st: &crate::DocState, gone: &[LayerId]) -> Option<LayerId> {
    let active = st.active_layer?;
    let removed: HashSet<LayerId> = gone.iter().filter_map(|id| st.doc.layer(*id)).flat_map(ids_within).collect();
    let stays = |id: &LayerId| !removed.contains(id);
    let rows: Vec<LayerId> = crate::layer_multi_cmds::deletion_neighbours(&st.doc, active).into_iter().filter(stays).collect();
    let selected = st.selected_layers();
    // A selected layer inside a collapsed group is not among the rows.
    let kept = rows.iter().find(|id| selected.contains(id)).or_else(|| selected.iter().find(|id| stays(id)));
    // With the active layer itself inside a collapsed group, the rows hold every collapsed group's layers.
    let open = st.doc.path_of(active)?;
    let is_open =
        |group: &[usize]| open.starts_with(group) || st.doc.layer_at(group).is_some_and(|l| matches!(&l.content, LayerContent::Group(g) if g.expanded));
    let shown = |id: &&LayerId| st.doc.path_of(**id).is_some_and(|path| (1..path.len()).filter_map(|depth| path.get(..depth)).all(is_open));
    kept.or_else(|| rows.iter().find(shown)).copied()
}

/// `layer` and every layer inside it.
fn ids_within(layer: &Layer) -> Vec<LayerId> {
    let inside = layer.children().into_iter().flatten().flat_map(ids_within);
    std::iter::once(layer.id).chain(inside).collect()
}

/// What `delete_where` does when `find` names every top-level layer.
#[derive(Clone, Copy, PartialEq)]
enum LastLayer {
    /// Refuse: a document must keep at least one layer (Delete Hidden Layers).
    Refuse,
    /// Keep the topmost top-level layer, delete what is inside it that `find` names, and say nothing (#30025).
    Keep,
}

/// Whether [`LastLayer::Keep`] applies to the document: not to 32-bit, Lab and Indexed documents nor to documents
/// with artboards, which keep the [`LastLayer::Refuse`] behaviour (#30025).
fn keeps_last_layer(doc: &Document) -> bool {
    doc.depth != SampleType::F32 && !matches!(doc.mode, ColorMode::Lab | ColorMode::Indexed) && !doc.has_artboards()
}

/// With [`LastLayer::Keep`]: when `doomed` covers every top-level layer, the topmost one is spared.
fn spare_last(doc: &Document, doomed: &mut Vec<LayerId>) {
    if !doc.layers.is_empty()
        && doc.layers.iter().all(|l| doomed.contains(&l.id))
        && let Some(top) = doc.top_layer()
    {
        doomed.retain(|id| *id != top);
    }
}

/// Remove every layer `find` names (whole subtrees), keeping at least one layer. When no active layer is left
/// `next` becomes active, or the top layer when that is `None` or gone too.
/// `deleted` counts every layer that goes, the whole subtree of a removed group included, whether `find` named it or not.
fn delete_where(s: &mut Session, label: &str, find: fn(&Document) -> Vec<LayerId>, last: LastLayer, next: Option<LayerId>) -> Result<Value> {
    // 32-bit, Lab and Indexed documents and documents with artboards keep today's last-layer rule.
    let last = match s.active() {
        Some(st) if last == LastLayer::Keep && !keeps_last_layer(&st.doc) => LastLayer::Refuse,
        _ => last,
    };
    if last == LastLayer::Keep
        && let Some(st) = s.active()
    {
        // Nothing to delete and nothing to record: a lone empty layer or group, or a lone Background.
        let doc = &st.doc;
        let mut doomed = find(doc);
        let everything = !doc.layers.is_empty() && doc.layers.iter().all(|l| doomed.contains(&l.id));
        spare_last(doc, &mut doomed);
        let lone_background = matches!(doc.layers.as_slice(), [l] if doc.is_background(l.id));
        // A lone layer or group with nothing in it that Lock All keeps: nothing goes either.
        let lone_blank = matches!(doc.layers.as_slice(), [l] if has_nothing(l));
        if doomed.is_empty() && (everything || lone_background || lone_blank) {
            return Ok(json!({"deleted": 0}));
        }
    }
    let n = s.edit(label, |doc, active| {
        // The layers that go: a named layer with everything inside it, and the named layers deeper in the groups that stay.
        fn count(ls: &[Layer], doomed: &HashSet<LayerId>) -> usize {
            fn whole(l: &Layer) -> usize {
                1 + l.children().map_or(0, |ch| ch.iter().map(whole).sum())
            }
            ls.iter().map(|l| if doomed.contains(&l.id) { whole(l) } else { l.children().map_or(0, |ch| count(ch, doomed)) }).sum()
        }
        fn rec(ls: &mut Vec<Layer>, doomed: &HashSet<LayerId>) {
            ls.retain(|l| !doomed.contains(&l.id));
            for l in ls.iter_mut() {
                if let Some(ch) = l.children_mut() {
                    rec(ch, doomed);
                }
            }
        }
        let backup = doc.layers.clone();
        // The layers that lose their base, read before the doomed ones go (clip_group rule 3: layers
        // clipped to a deleted base are released).
        let mut doomed = find(doc);
        if last == LastLayer::Keep {
            spare_last(doc, &mut doomed);
        }
        let doomed: HashSet<LayerId> = doomed.into_iter().collect();
        let before = crate::clip_group::Before::deleting(doc, &doomed);
        let bound = crate::variables_cmds::bound_layers(doc);
        let n = count(&doc.layers, &doomed);
        rec(&mut doc.layers, &doomed);
        if doc.layers.is_empty() {
            doc.layers = backup;
            return Err(EngineError::Other("a document must keep at least one layer".into()));
        }
        crate::clip_group::settle(doc, &[], &before, false);
        crate::variables_cmds::drop_unbound(doc, &bound);
        if active.is_none_or(|id| doc.layer(id).is_none()) {
            *active = next.filter(|id| doc.layer(*id).is_some()).or_else(|| doc.top_layer());
        }
        Ok(n)
    })?;
    Ok(json!({"deleted": n}))
}

/// Delete Hidden Layers is off while Lock All, its own or a group's, protects a layer whose eye is off (#30491).
pub fn can_delete_hidden_layers(s: &Session) -> std::result::Result<(), String> {
    let doc = &s.active().ok_or("no document open")?.doc;
    let locked = doc.walk().into_iter().find(|(path, _, l)| {
        // Layers of an artboard were not part of the measured refusal.
        !l.visible && doc.locks_at(path).all && doc.artboard_of(l.id).is_none()
    });
    locked.map_or(Ok(()), |(_, _, l)| crate::commands::check_all_unlocked(doc, l.id).map_err(|e| e.to_string()))
}

/// The layers Delete Hidden Layers removes: those whose own eye is off, and those clipped to one of them, which don't
/// show either (#30499). A visible clipped layer with Lock All on it, around it or inside it stays, and `delete_where`
/// releases it. The menu reads this list to grey Hidden Layers when it would take every top-level layer.
pub fn hidden_layers(doc: &Document) -> Vec<LayerId> {
    // A hidden layer goes even when locked, so it keeps nothing around it.
    fn holds_lock(l: &Layer) -> bool {
        l.visible && (l.locks.all || l.children().is_some_and(|c| c.iter().any(holds_lock)))
    }
    fn rec(ls: &[Layer], locked: bool, out: &mut Vec<LayerId>) {
        let mut base_hidden = false;
        for l in ls {
            if !l.clipped {
                base_hidden = !l.visible;
            }
            if !l.visible || (l.clipped && base_hidden && !locked && !holds_lock(l)) {
                out.push(l.id);
            }
            if let Some(children) = l.children() {
                rec(children, locked || l.locks.all, out);
            }
        }
    }
    let mut out = Vec::new();
    rec(&doc.layers, false, &mut out);
    out
}

/// The layers Delete All Empty Layers removes. Lock All on a group protects everything in it (#30018).
fn empty_layers(doc: &Document) -> Vec<LayerId> {
    fn rec(ls: &[Layer], keep_styled: bool, out: &mut Vec<LayerId>) {
        for l in ls {
            if is_empty_layer(l, keep_styled) {
                out.push(l.id);
            }
            if let LayerContent::Group(g) = &l.content
                && !l.locks.all
            {
                rec(&g.children, keep_styled, out);
            }
        }
    }
    // Artboards and 32-bit, Lab and Indexed documents keep the older rule: a mask or effects keep an
    // empty pixel layer (#30021 leaves these unmeasured).
    let keep_styled = doc.has_artboards() || doc.depth == SampleType::F32 || matches!(doc.mode, ColorMode::Lab | ColorMode::Indexed);
    let mut out = Vec::new();
    rec(&doc.layers, keep_styled, &mut out);
    out
}

/// Nothing in the layer (or, for a group, in any layer inside it), whatever Lock All says. Only asked where
/// [`keeps_last_layer`] holds, so a mask or effects are not content (#30021).
fn has_nothing(l: &Layer) -> bool {
    match &l.content {
        LayerContent::Raster(s) => s.content_bounds().is_empty() && s.default_is_clear(),
        LayerContent::Group(g) => g.children.iter().all(has_nothing),
        LayerContent::Smart(so) => has_no_render(so),
        _ => false,
    }
}

/// An embedded smart object whose render has no pixels (#30024). No render at all is "unknown", and linked
/// objects and ones with smart filters keep today's behaviour.
fn has_no_render(so: &SmartObject) -> bool {
    matches!(so.source, SmartSource::Embedded { .. }) && so.smart_filters.is_empty() && so.cache.as_ref().is_some_and(|c| c.content_bounds().is_empty())
}

/// Nothing in the layer (no tiles and a clear default pixel), and no Lock All that keeps it (#30018). A mask or effects are not content (#30021), unless `keep_styled`
/// (artboard, 32-bit, Lab and Indexed documents), where they still keep an empty pixel layer. A group without any layer goes even when locked.
fn is_empty_layer(l: &Layer, keep_styled: bool) -> bool {
    match &l.content {
        LayerContent::Raster(s) => {
            !l.locks.all && s.content_bounds().is_empty() && s.default_is_clear() && (!keep_styled || (l.mask.is_none() && l.effects.items.is_empty()))
        }
        LayerContent::Group(g) => g.children.is_empty() || (!l.locks.all && g.children.iter().all(|c| is_empty_layer(c, keep_styled))),
        // An embedded smart object whose render has no pixels (#30024).
        LayerContent::Smart(so) => !l.locks.all && has_no_render(so),
        _ => false,
    }
}

/// Layer › Ungroup Layers: replace the selected group with its children in place, selecting
/// every former direct child with the topmost one active (#17362). Ungrouping an empty group
/// next to other layers simply removes it; when it is the only root layer the edit is refused,
/// as `layer.delete` refuses to drop the last layer (#11118).
fn ungroup(s: &mut Session, p: &Value) -> Result<Value> {
    let id = layer_param(s, p)?;
    let former = s.edit("Ungroup Layers", |doc, active| {
        let path = doc.path_of(id).ok_or(EngineError::NoLayer(id))?;
        let g = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
        let LayerContent::Group(group) = &g.content else {
            return Err(EngineError::Other("the active layer is not a group".into()));
        };
        let children = group.children.clone();
        let (&idx, parent) = path.split_last().ok_or(EngineError::NoLayer(id))?;
        // Ungrouping the only root layer when it is an empty group would leave the document
        // with no layers at all; `layer.delete` refuses to drop the last layer, so refuse here
        // too instead (#11118).
        if parent.is_empty() && children.is_empty() && doc.layers.len() == 1 {
            return Err(EngineError::Other("a document must keep at least one layer".into()));
        }
        let sib = if parent.is_empty() { &mut doc.layers } else { doc.layer_at_mut(parent).and_then(Layer::children_mut).ok_or(EngineError::NoLayer(id))? };
        sib.remove(idx);
        let top = children.last().map(|l| l.id);
        let ids: Vec<LayerId> = children.iter().map(|l| l.id).collect();
        for (k, l) in children.into_iter().enumerate() {
            sib.insert(idx + k, l);
        }
        *active = top.or_else(|| doc.top_layer());
        Ok(ids)
    })?;
    // The measured reference row: every former direct child is selected and the first (topmost)
    // one is active; any other selection is replaced. An empty group leaves today's target
    // (not measured).
    if let Some(top) = former.last().copied() {
        crate::layer_multi_cmds::reselect(s, former, Some(top));
    }
    Ok(Value::Null)
}

/// The layers Hide Layers acts on: the named one, else every selected layer.
fn hide_targets(s: &Session, p: &Value) -> Result<Vec<LayerId>> {
    if crate::layer_multi_cmds::multi(s, p) { Ok(crate::layer_multi_cmds::selected(s)) } else { Ok(vec![layer_param(s, p)?]) }
}

/// `admit` hook: the Index layer of a transparent Indexed Color document can't be hidden (#26992).
/// Refused here, before a floating selection drops, so the piece stays floating.
pub(crate) fn admit_hiding_index_layer(s: &Session, id: &str, p: &Value) -> Result<()> {
    // Every command passes this hook: leave the ones that cannot hide a layer before the Index layer test,
    // which reads every pixel of an opaque Background.
    let hides = match id {
        "layer.hideLayers" => true,
        "layer.setProps" => p.get("visible").and_then(Value::as_bool) == Some(false),
        _ => false,
    };
    if !hides {
        return Ok(());
    }
    let Some(doc) = s.active().map(|st| &st.doc) else { return Ok(()) };
    // A hidden Background or a document without a transparent entry has nothing to refuse.
    let Some(background) = doc.background().filter(|layer| layer.visible) else { return Ok(()) };
    if doc.mode != photocraft_color::ColorMode::Indexed || !doc.color_table.as_ref().is_some_and(|table| table.transparent.is_some()) {
        return Ok(());
    }
    let targets = if id == "layer.hideLayers" { hide_targets(s, p)? } else { crate::cmd::table::model::layer_menu::prop_targets(s, p)? };
    if targets.contains(&background.id) && is_transparent_index(doc) {
        return Err(EngineError::BadParams { cmd: id.into(), msg: "the Index layer cannot be hidden".into() });
    }
    Ok(())
}

fn set_visible(s: &mut Session, p: &Value, visible: bool) -> Result<Value> {
    if crate::layer_multi_cmds::multi(s, p) {
        return crate::layer_multi_cmds::set_visible_selected(s, visible);
    }
    let id = layer_param(s, p)?;
    s.edit_visibility("Layer Visibility", |doc, _| {
        doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?.visible = visible;
        Ok(())
    })?;
    Ok(Value::Null)
}

/// Layer › Hide Layers (⌘,): hide the targeted layers, or show them when every one is already
/// hidden, as Photoshop's item does (it reads Show Layers then), so ⌘, toggles.
fn hide_or_show(s: &mut Session, p: &Value) -> Result<Value> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let targets = hide_targets(s, p)?;
    // Dispatch asks this before a floating selection drops; a direct call of the command refuses too.
    admit_hiding_index_layer(s, "layer.hideLayers", p)?;
    let all_hidden = targets.iter().all(|id| st.doc.layer(*id).is_some_and(|l| !l.visible));
    set_visible(s, p, all_hidden)
}

/// `/`: Lock Transparent Pixels on or off for the targeted layers, as the Layers panel's first lock
/// button does. With several layers targeted, any unlocked one means lock them all. The
/// Background, which can't take this lock, is left out.
fn toggle_lock_transparency(s: &mut Session, p: &Value) -> Result<Value> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let targets: Vec<LayerId> = if crate::layer_multi_cmds::multi(s, p) { crate::layer_multi_cmds::selected(s) } else { vec![layer_param(s, p)?] };
    let targets: Vec<LayerId> = targets.into_iter().filter(|id| st.doc.layer(*id).is_some_and(|l| !st.doc.is_background(l.id))).collect();
    if targets.is_empty() {
        return Err(EngineError::Other("the Background layer can't lock transparent pixels".into()));
    }
    let lock = !targets.iter().all(|id| st.doc.layer(*id).is_some_and(|l| l.locks.transparency));
    s.edit(if lock { "Lock Transparent Pixels" } else { "Unlock Transparent Pixels" }, |doc, _| {
        for id in &targets {
            doc.layer_mut(*id).ok_or(EngineError::NoLayer(*id))?.locks.transparency = lock;
        }
        Ok(())
    })?;
    Ok(json!({"locked": lock}))
}

/// Is the layer at `path` shown alone: it and its enclosing groups visible, every layer outside
/// it hidden (the layers inside a group keep their own visibility)?
fn shown_alone(doc: &Document, path: &[usize]) -> bool {
    doc.walk().iter().all(|(p, _, l)| if path.starts_with(p) { l.visible } else { p.starts_with(path) || !l.visible })
}

/// ⌥-click on a layer's eye: show only that layer (and its enclosing groups), or, when it already
/// is shown alone, restore every layer's visibility from before (every layer shown when there is
/// no snapshot). ⌥-clicking another eye while one layer is shown alone moves the solo and keeps
/// the snapshot. One history step either way; the snapshot is view state.
fn show_only(s: &mut Session, p: &Value) -> Result<Value> {
    let id = layer_param(s, p)?;
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let doc = &st.doc;
    let path = doc.path_of(id).ok_or(EngineError::NoLayer(id))?;
    // The snapshot only counts while its solo is still in effect (an undo or a plain eye click ends it).
    let saved = st.show_only.as_ref().filter(|(prev, _)| doc.path_of(*prev).is_some_and(|pp| shown_alone(doc, &pp)));
    let walk = doc.walk();
    let solo = !shown_alone(doc, &path);
    let (label, rows, next): (_, Vec<(Vec<usize>, bool)>, _) = if solo {
        let snapshot = saved.map_or_else(|| walk.iter().map(|(_, _, l)| (l.id, l.visible)).collect(), |(_, v)| v.clone());
        // Layers inside the shown layer keep their visibility.
        let rows = walk.iter().filter(|(p, _, _)| p.len() <= path.len() || !p.starts_with(&path)).map(|(p, _, _)| (p.clone(), path.starts_with(p))).collect();
        ("Layer Visibility", rows, Some((id, snapshot)))
    } else {
        let before: Option<std::collections::HashMap<LayerId, bool>> = saved.map(|(_, v)| v.iter().copied().collect());
        // Layers added since the snapshot keep their current visibility.
        let rows = walk.iter().map(|(p, _, l)| (p.clone(), before.as_ref().is_none_or(|b| b.get(&l.id).copied().unwrap_or(l.visible)))).collect();
        ("Layer Visibility", rows, None)
    };
    s.edit_visibility(label, |doc, _| {
        for (p, visible) in &rows {
            if let Some(l) = doc.layer_at_mut(p) {
                l.visible = *visible;
            }
        }
        Ok(())
    })?;
    if let Some(st) = s.active_mut() {
        st.show_only = next;
    }
    Ok(json!({ "shownAlone": solo }))
}

/// Refuses a canvas `render_layer` cannot fill. Past the compositor's pixel cap it returns an
/// empty buffer, which used to reach the region length assert (#25729); below the cap it returns
/// a full buffer, so every size the compositor still renders keeps rasterizing.
fn check_content_area(canvas: photocraft_geom::Rect) -> Result<()> {
    crate::allocation::check_dense_within(canvas, 16, 16 * photocraft_compose::MAX_RENDER_PIXELS, "Rasterize Layer")
}

/// A solid or gradient fill layer's content in a CMYK document, in the inks the compositor draws:
/// the layer's cached rendering while it is current, else the fill through the document's own
/// profile, laid out in the layer's frame. A trip through RGB would give the built-in conversion's
/// inks. `None` for anything else, and past the compositor's per-render limit.
fn cmyk_fill_content(doc: &Document, l: &Layer) -> Option<photocraft_raster::Surface> {
    let LayerContent::Fill(f) = &l.content else { return None };
    let canvas = doc.bounds();
    if doc.mode != photocraft_color::ColorMode::Cmyk
        || matches!(f, photocraft_doc::Fill::Pattern { .. })
        || u64::from(canvas.width()) * u64::from(canvas.height()) > photocraft_compose::MAX_RENDER_PIXELS
    {
        return None;
    }
    let surface = match &l.fill_cache {
        Some(c) if c.fill == *f => {
            let mut s = photocraft_raster::Surface::new(c.surface.format());
            s.write_region(canvas, &c.surface.read_region(canvas));
            s.prune();
            s
        }
        _ => photocraft_color::convert::with_cmyk_space(photocraft_compose::cmyk_space(doc).as_ref(), || {
            photocraft_compose::gradient_fill::render_cmyk_fill(f, canvas, photocraft_compose::fill_frame(l, canvas), doc.depth)
        })?,
    };
    let fmt = doc.pixel_format();
    Some(if surface.format() == fmt { surface } else { surface.convert(fmt) })
}

/// Pixels of a fill or smart-object layer's content alone (no mask, effects or opacity).
fn content_pixels(doc: &Document, l: &Layer) -> Result<photocraft_raster::Surface> {
    let mut tmp = l.clone();
    tmp.mask = None;
    tmp.vector_mask = None;
    tmp.effects.items.clear();
    tmp.opacity = 1.0;
    tmp.fill_opacity = 1.0;
    tmp.blend = photocraft_color::BlendMode::Normal;
    tmp.clipped = false;
    tmp.visible = true;
    if let Some(s) = cmyk_fill_content(doc, l) {
        return Ok(s);
    }
    let canvas = doc.bounds();
    let fmt = doc.pixel_format();
    let n = fmt.channels();
    check_content_area(canvas)?;
    let buf = photocraft_compose::render_layer(&tmp, canvas);
    let mut data = vec![0.0f32; buf.px.len() * n];
    for (p, out) in buf.px.iter().zip(data.chunks_exact_mut(n)) {
        from_rgba_into(&fmt, *p, out);
    }
    let mut s = photocraft_raster::Surface::new(fmt);
    if !buf.rect.is_empty() {
        s.write_region(buf.rect, &data);
    }
    s.prune();
    Ok(s)
}

pub fn kind_of(s: &Session, id: LayerId) -> Option<&'static str> {
    let d = s.active()?;
    let l = d.doc.layer(id)?;
    Some(match &l.content {
        // A generative layer: Rasterize › Layer keeps its pixels, drops its variations.
        _ if l.generative.is_some() => "generative",
        LayerContent::Text(_) => "type",
        LayerContent::Shape(_) => "shape",
        LayerContent::Fill(_) => "fill",
        LayerContent::Smart(_) => "smart",
        _ => return None,
    })
}

fn has_vector_mask(s: &Session, id: LayerId, only: Option<&str>) -> bool {
    only.is_none() && s.active().and_then(|d| d.doc.layer(id)).is_some_and(|l| l.vector_mask.is_some())
}

/// Whether `rasterize_one` has something to do for this layer.
fn has_rasterize_work(s: &Session, id: LayerId, only: Option<&str>) -> bool {
    kind_of(s, id).is_some_and(|k| only.is_none_or(|o| o == k)) || has_vector_mask(s, id, only)
}

/// Rasterize one layer; `only` restricts it to one kind. Without `only` (Rasterize › Layer / All
/// Layers: "all vector data") a vector mask becomes a pixel mask too; layer effects stay live, as
/// in Photoshop (Rasterize › Layer Style bakes them). Returns false when there was nothing to do.
pub fn rasterize_one(s: &mut Session, id: LayerId, only: Option<&str>, key: &str) -> Result<bool> {
    let vector_mask = has_vector_mask(s, id, only);
    let content = rasterize_content(s, id, only, key)?;
    if vector_mask {
        s.execute("layer.rasterize.vectorMask", json!({"layer": id.0, "coalesce": key}))?;
    }
    Ok(content || vector_mask)
}

fn rasterize_content(s: &mut Session, id: LayerId, only: Option<&str>, key: &str) -> Result<bool> {
    let Some(kind) = kind_of(s, id).filter(|k| only.is_none_or(|o| o == *k)) else { return Ok(false) };
    match kind {
        "type" => {
            s.execute("type.rasterize", json!({"layer": id.0, "coalesce": key}))?;
        }
        "shape" => {
            s.execute("layer.rasterize.shape", json!({"layer": id.0, "coalesce": key}))?;
        }
        "generative" => {
            s.coalesce_request = Some(key.to_string());
            let r = s.edit("Rasterize Layer", |doc, _| {
                // The pixels showing stay; the prompt and the other variations go (#17243).
                doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?.generative = None;
                Ok(())
            });
            s.coalesce_request = None;
            r?;
        }
        "smart" => {
            s.coalesce_request = Some(key.to_string());
            let r = s.edit("Rasterize Smart Object", |doc, _| {
                let snapshot = doc.clone();
                let mut snap = doc.layer(id).cloned().ok_or(EngineError::NoLayer(id))?;
                if matches!(snap.content, LayerContent::Smart(ref sm) if sm.cache.is_none()) {
                    let _ = crate::smart_cmds::refresh_layer(&snapshot, &mut snap);
                }
                let fmt = snapshot.pixel_format();
                let surface = match &mut snap.content {
                    LayerContent::Smart(sm) => match sm.cache.take() {
                        Some(c) => c,
                        None => content_pixels(&snapshot, &snap)?,
                    },
                    _ => return Err(EngineError::Other(format!("layer {} is not a smart object", id.0))),
                };
                let surface = if surface.format() == fmt { surface } else { surface.convert(fmt) };
                let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
                l.content = LayerContent::Raster(surface);
                l.psd_blocks.retain(|(k, _)| k != b"SoLd" && k != b"SoLE" && k != b"PlLd");
                Ok(())
            });
            s.coalesce_request = None;
            r?;
        }
        _ => {
            s.coalesce_request = Some(key.to_string());
            let r = s.edit("Rasterize Fill Content", |doc, _| {
                let snap = doc.layer(id).cloned().ok_or(EngineError::NoLayer(id))?;
                let px = content_pixels(doc, &snap)?;
                let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
                l.content = LayerContent::Raster(px);
                l.frame = None;
                l.psd_blocks.retain(|(k, _)| k != b"pcFr");
                l.fill_cache = None;
                // The PSD fill or placed-layer blocks no longer describe the layer: kept, they
                // would reopen it as a fill layer or smart object and drop these pixels.
                l.psd_blocks.retain(|(k, _)| !matches!(k, b"SoCo" | b"GdFl" | b"PtFl" | b"SoLd" | b"PlLd" | b"SoLE"));
                Ok(())
            });
            s.coalesce_request = None;
            r?;
        }
    }
    Ok(true)
}

/// Layer › Rasterize › Layer / Type / Shape / Fill Content / Smart Object. With a `layer` param,
/// just that layer. Otherwise, as in Photoshop ("select the layer or layers you'd like to
/// rasterize"), every selected layer the command applies to, in one history step.
pub(crate) fn rasterize(s: &mut Session, p: &Value, only: Option<&'static str>) -> Result<Value> {
    let ids = crate::layer_multi_cmds::targets(s, p)?;
    if only == Some("fill")
        && let [id] = ids[..]
        && s.active().and_then(|d| d.doc.layer(id)).is_some_and(|l| matches!(l.content, LayerContent::Shape(_)))
    {
        return rasterize_shape_fill(s, id);
    }
    if only == Some("smart") {
        // Refused before a step starts: a smart object under Lock All keeps its contents, as in
        // the reference application (#18460). Rasterize > Layer and All Layers were not measured.
        crate::smart_cmds::lock_all(s, &crate::smart_cmds::rasterize_targets(s, p)?)?;
    }
    rasterize_layers(s, ids, only, rasterize_one)
}

/// Why Rasterize › Fill Content doesn't take the shape layer `l` of `doc` (#30586); `None` when it does. It takes a shape of
/// one path with a fill and no stroke. Several paths were not measured, and a stroke would be lost. A feather too large for
/// the shape renderer's blur budget is refused, as the shape is drawn hard-edged and a vector mask would not be. So is a layer with
/// Transparency Shapes Layer off and one of the special blend modes ([`photocraft_compose::psblend::fill_is_special`]), which
/// treat the shape's edge alpha as Fill, where a vector mask's coverage is not. With layer effects the
/// picture must stay too: they follow the pixels, which end at the canvas and can be transparent, and no longer the path
/// ([`effects_need_the_shape`]).
pub fn shape_fill_refusal(doc: &Document, l: &Layer) -> Option<&'static str> {
    let LayerContent::Shape(shape) = &l.content else { return Some("the layer is not a shape layer") };
    if shape.stroke.as_ref().is_some_and(|stroke| stroke.width > 0.0 && stroke.opacity > 0.0) {
        Some("the shape has a stroke, which its fill content would not keep: rasterize the shape instead")
    } else if shape.fill.is_none() {
        Some("the shape has no fill")
    } else if shape.path.is_empty() {
        Some("the shape's path is empty")
    } else if shape.path.subpaths.len() != 1 || l.vector_mask.is_some() {
        Some("Fill Content takes a shape of a single path only")
    } else if !feather_fits(shape, doc.bounds()) {
        Some("the shape's feather is too large to blur at once: it is drawn hard-edged, and its vector mask would be soft")
    } else if !l.advanced.transparency_shapes && photocraft_compose::psblend::fill_is_special(l.blend) {
        Some("with Transparency Shapes Layer off, this blend mode treats the shape's edge as Fill, and its vector mask would blend it differently")
    } else if effects_need_the_shape(l) {
        Some("the layer's effects would change: they are laid out over the shape or ignore its outline")
    } else if photocraft_compose::effects::has_effects(l) && (leaves_canvas(&shape.path, doc.bounds()) || !shape.fill.as_ref().is_some_and(is_opaque)) {
        Some("the layer's effects would change: the shape reaches past the canvas, or its fill is not opaque")
    } else {
        None
    }
}

/// Whether the effects of the shape layer `l` depend on its content being the shape: a Gradient Overlay, say, spans the
/// shape's bounds, and with Transparency Shapes Layer off the effects cover the whole layer, which a vector mask would limit.
fn effects_need_the_shape(l: &Layer) -> bool {
    photocraft_compose::effects::spans_frame(l) || photocraft_compose::advanced::shapeless(l)
}

/// Whether the shape's feather is blurred as it is for a vector mask. The shape renderer keeps a feathered fill's edge hard
/// when the blur's region on the canvas is over the feather budget, while a vector mask is blurred in blocks and stays soft.
fn feather_fits(shape: &photocraft_doc::ShapeLayer, canvas: photocraft_geom::Rect) -> bool {
    let sigma = photocraft_vector::feather::feather_sigma(shape.feather);
    if sigma <= 0.0 {
        return true;
    }
    let region = photocraft_vector::feather::path_area(&shape.path, sigma).intersect(&canvas);
    photocraft_vector::fits_feather_budget(region.width() as usize, region.height() as usize)
}

fn leaves_canvas(path: &photocraft_doc::Path, canvas: photocraft_geom::Rect) -> bool {
    let (left, top, right, bottom) = (f64::from(canvas.x0), f64::from(canvas.y0), f64::from(canvas.x1), f64::from(canvas.y1));
    path.inverted || path.control_bounds().is_some_and(|(x0, y0, x1, y1)| x0 < left || y0 < top || x1 > right || y1 > bottom)
}

/// Whether `fill` covers what it is drawn on everywhere. A pattern can have holes, so it doesn't count.
fn is_opaque(fill: &photocraft_doc::Fill) -> bool {
    match fill {
        photocraft_doc::Fill::Solid(color) => color.alpha >= 1.0,
        photocraft_doc::Fill::Gradient { stops, opacity_stops, .. } => {
            // A gradient without stops draws nothing.
            !stops.is_empty() && stops.iter().all(|(_, color)| color.alpha >= 1.0) && opacity_stops.iter().all(|(_, opacity)| *opacity >= 1.0)
        }
        photocraft_doc::Fill::Pattern { .. } => false,
    }
}

/// Rasterize › Fill Content on a shape layer (#30586): its fill as pixels over the whole canvas, and its path as the vector
/// mask that shows them where the shape was. Layer effects stay live.
fn rasterize_shape_fill(s: &mut Session, id: LayerId) -> Result<Value> {
    s.edit(rasterize_label(Some("fill")), |doc, _| {
        let l = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
        if let Some(reason) = shape_fill_refusal(doc, l) {
            return Err(EngineError::Other(reason.into()));
        }
        let LayerContent::Shape(shape) = &l.content else { return Err(nothing_to_rasterize(Some("fill"), false)) };
        let canvas = doc.bounds();
        check_content_area(canvas)?;
        // With no density the path hides nothing, while the fill is still laid out on it.
        let bare = photocraft_doc::ShapeLayer { density: 0.0, feather: 0.0, stroke: None, cache: None, psd_raw: None, ..shape.clone() };
        let pixels = photocraft_compose::shape_paint::render_shape(doc, &bare, doc.pixel_format(), canvas);
        // Align Edges moves the path a shape is drawn with; a vector mask has no such setting.
        let path = photocraft_vector::align_edges::aligned_path(shape, photocraft_vector::DEFAULT_TOLERANCE).unwrap_or_else(|| shape.path.clone());
        let mask = photocraft_doc::VectorMask { density: shape.density, feather: shape.feather, ..photocraft_doc::VectorMask::new(path) };
        let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
        l.content = LayerContent::Raster(pixels);
        l.vector_mask = Some(mask);
        // It did nothing on the shape, and would now cut the effects off at the path.
        l.advanced.vector_mask_hides_effects = false;
        l.fill_cache = None;
        // They describe a shape layer, and would reopen this one as such.
        l.psd_blocks.retain(|(k, _)| !crate::vector_cmds::SHAPE_BLOCKS.contains(&k));
        Ok(())
    })?;
    Ok(json!({"layer": id.0, "layers": [id.0]}))
}

/// The history label of a Rasterize step: the kind it was limited to, or plain "Rasterize".
fn rasterize_label(only: Option<&str>) -> &'static str {
    match only {
        Some("type") => "Rasterize Type",
        Some("shape") => "Rasterize Shape",
        Some("fill") => "Rasterize Fill Content",
        Some("smart") => "Rasterize Smart Object",
        _ => "Rasterize",
    }
}

fn nothing_to_rasterize(only: Option<&str>, many: bool) -> EngineError {
    EngineError::Other(match (only, many) {
        (Some(k), false) => format!("the layer is not a {k} layer"),
        (Some(k), true) => format!("none of the selected layers is a {k} layer"),
        (None, false) => "the layer has nothing to rasterize".into(),
        (None, true) => "none of the selected layers has anything to rasterize".into(),
    })
}

/// Convert `ids` with `convert` as one history step; a layer that fails takes back the ones
/// converted before it (#4974).
fn rasterize_layers(
    s: &mut Session,
    ids: Vec<LayerId>,
    only: Option<&str>,
    convert: impl Fn(&mut Session, LayerId, Option<&str>, &str) -> Result<bool>,
) -> Result<Value> {
    let many = ids.len() > 1;
    // Refused before a step starts: a failed `compound` still moves the revision, and a command
    // that changes nothing must leave it alone.
    if !ids.iter().any(|&id| has_rasterize_work(s, id, only)) {
        return Err(nothing_to_rasterize(only, many));
    }
    let key = step_key(s, "rasterize");
    let (first, done) = crate::analysis_cmds::compound(s, rasterize_label(only), |s| {
        let mut done = Vec::new();
        for id in ids {
            if convert(s, id, only, &key)? {
                done.push(id.0);
            }
        }
        let Some(&first) = done.first() else { return Err(nothing_to_rasterize(only, many)) };
        Ok((first, done))
    })?;
    let active = s.active().and_then(|d| d.active_layer).map(|id| id.0).filter(|id| done.contains(id));
    Ok(json!({"layer": active.unwrap_or(first), "layers": done}))
}

pub(crate) fn rasterize_all(s: &mut Session) -> Result<Value> {
    let ids: Vec<LayerId> = s.active().map(|d| d.doc.walk().into_iter().map(|(_, _, l)| l.id).collect()).unwrap_or_default();
    let ids: Vec<LayerId> = ids.into_iter().filter(|&id| has_rasterize_work(s, id, None)).collect();
    if ids.is_empty() {
        return Ok(json!({"rasterized": 0}));
    }
    let key = step_key(s, "rasterizeAll");
    let n = crate::analysis_cmds::compound(s, "Rasterize All Layers", |s| {
        let mut n = 0;
        for id in ids {
            // Every sub-step shares one history entry via the coalescing key.
            if rasterize_one(s, id, None, &key)? {
                n += 1;
            }
        }
        Ok(n)
    })?;
    Ok(json!({"rasterized": n}))
}

/// The scale, in percent, that keeps the printed size of something copied at `from` ppi in a document at `to` ppi.
fn size_percent(from: f32, to: f32) -> f64 {
    let percent = f64::from(to) / f64::from(from) * 100.0;
    // Files store the resolution rounded (72 ppi can come back as 72.009): that is no other resolution.
    let same = (percent - 100.0).abs() < 0.02;
    if percent.is_finite() && percent > 0.0 && !same { percent } else { 100.0 }
}

/// Scale the sizes. A style without any, such as a Color Overlay, keeps its original PSD block.
fn scale_pasted(fx: &mut photocraft_doc::Effects, percent: f64) {
    let copied = fx.clone();
    crate::image_cmds::scale_effects_rounded(fx, percent);
    if fx.items == copied.items {
        *fx = copied;
    }
}

// ---------- registry ----------

pub fn specs() -> Vec<CommandSpec> {
    macro_rules! spec {
        ($id:expr, $label:expr, $menu:expr, $sc:expr, $params:expr, $enabled:expr, $run:expr) => {
            CommandSpec { id: $id, label: $label, menu: $menu, shortcut: $sc, params: $params, enabled: $enabled, journal: true, run: $run }
        };
    }
    vec![
        spec!(
            "edit.stroke",
            "Stroke…",
            &["Edit"],
            None,
            r##"{"width":1..250=1,"color":"#rrggbb|[r,g,b,a]"=foreground,"location":"inside|center|outside"="center","mode":"any layer blend mode"="normal","opacity":0..100=100,"preserveTransparency":bool=false}"##,
            has_pixels,
            stroke
        ),
        spec!("edit.transform.rotate180", "Rotate 180°", &["Edit", "Transform"], None, TRANSFORM_TARGET, has_layer, |s, p| transform_preset(
            s,
            p,
            "rotate180"
        )),
        spec!("edit.transform.rotate90Cw", "Rotate 90° Clockwise", &["Edit", "Transform"], None, TRANSFORM_TARGET, has_layer, |s, p| transform_preset(
            s,
            p,
            "rotate90Cw"
        )),
        spec!("edit.transform.rotate90Ccw", "Rotate 90° Counter Clockwise", &["Edit", "Transform"], None, TRANSFORM_TARGET, has_layer, |s, p| {
            transform_preset(s, p, "rotate90Ccw")
        }),
        spec!("edit.transform.flipHorizontal", "Flip Horizontal", &["Edit", "Transform"], None, TRANSFORM_TARGET, has_layer, |s, p| transform_preset(
            s,
            p,
            "flipHorizontal"
        )),
        spec!(
            "edit.transform.flipVertical",
            "Flip Vertical",
            &["Edit", "Transform"],
            None,
            r#"{"layer":id|name|{"name":str}|{"background":true}?,"target":"pixels"|"mask"|"vectorMask"|"quickMask"|{"channel":i}=Channels panel target}"#,
            has_layer,
            |s, p| transform_preset(s, p, "flipVertical")
        ),
        spec!(
            "edit.pasteSpecial.pasteInto",
            "Paste Into",
            &["Edit", "Paste Special"],
            Some("Cmd+Alt+Shift+V"),
            concat!(r#"{"center":[x,y]?,"#, crate::edit_cmds::paste_target!(), "}"),
            has_clip_and_selection,
            |s, p| paste_into(s, p, false)
        ),
        spec!(
            "edit.pasteSpecial.pasteOutside",
            "Paste Outside",
            &["Edit", "Paste Special"],
            None,
            concat!(r#"{"center":[x,y]?,"#, crate::edit_cmds::paste_target!(), "}"),
            has_clip_and_selection,
            |s, p| paste_into(s, p, true)
        ),
        spec!("select.reselect", "Reselect", &["Select"], Some("Cmd+Shift+D"), "{}", can_reselect, |s, _| {
            let m = reselect_target(s).ok_or(EngineError::Other("there is no selection to restore".into()))?;
            s.edit("Reselect", |doc, _| {
                doc.selection = Some(m);
                Ok(())
            })?;
            Ok(json!({"selected": true}))
        }),
        spec!(
            "image.adjustments.equalize",
            "Equalize",
            &["Image", "Adjustments"],
            None,
            r#"{"selectedAreaOnly":bool=true (with a selection, false equalizes the layer within the canvas by the selection's histogram)}"#,
            crate::adjust_cmds::has_adjustable,
            equalize
        ),
        spec!("image.revealAll", "Reveal All", &["Image"], None, "{}", reveal_all_enabled, |s, _| {
            let d = s.active().ok_or(EngineError::NoDocument)?;
            let all = reveal_all_bounds(&d.doc);
            if all == d.doc.bounds() {
                return Ok(json!({"changed": false}));
            }
            // One History step named as in Photoshop, not the crop's "Crop". The Background stays a
            // Background, unlike a Crop tool crop with Delete Cropped Pixels off (#10867).
            let p = json!({"x": all.x0, "y": all.y0, "width": all.width(), "height": all.height(), "deleteCroppedPixels": false});
            // The crop runs without `Session::execute`, so it passes the session's gate here, as a
            // command run on Reveal All's behalf would.
            if let Some(gate) = s.authorize {
                gate("image.crop", &p)?;
            }
            crate::analysis_cmds::compound(s, "Reveal All", |s| crate::image_cmds::crop_keeping_background(s, &p))?;
            Ok(json!({"changed": true}))
        }),
        spec!(
            "layer.new.layerFromBackground",
            "Layer From Background…",
            &["Layer", "New"],
            None,
            r##"{"ifPresent":bool=false (true: a document without a Background is left as it is, as a Photoshop action's step needs on an image that opened as a normal layer),"select":bool=true (false: the targeted layer stays targeted),"show":bool=true (true: a hidden Background becomes a visible layer, as the menu command does; false: it keeps its visibility, as an action's step does),"name":str?=the lowest free "Layer N" from 0 (empty or spaces: that default),"color":"none|red|orange|yellow|green|seafoam|blue|indigo|magenta|fuchsia|violet|gray"="none","mode":"Normal|Multiply|…"="Normal" (not Pass Through; modes the New Layer dialog greys are an error; in the desktop app a menu request with one in a Grayscale or Lab document opens the dialog with Mode Normal instead),"opacity":0..1=1 (clamped)} (no params: the menu item opens the New Layer dialog)"##,
            has_background,
            layer_from_background
        ),
        spec!("layer.layerStyle.copyLayerStyle", "Copy Layer Style", &["Layer", "Layer Style"], None, r##"{"layer":id?}"##, has_layer, |s, p| {
            let id = layer_param(s, p)?;
            let d = s.active().ok_or(EngineError::NoDocument)?;
            let l = d.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
            let mut effects = l.effects.clone();
            let mut patterns = Vec::new();
            let mut capture_pattern = |name: &mut String, pattern_id: &mut String| {
                if let Ok(pattern) = crate::pattern_cmds::resolve_or_named(s, pattern_id, &json!({"pattern": pattern_id, "patternName": name})) {
                    *name = pattern.name.clone();
                    *pattern_id = pattern.id.clone();
                    if !patterns.iter().any(|existing: &photocraft_doc::Pattern| existing.id == pattern.id) {
                        patterns.push(pattern);
                    }
                }
            };
            for effect in &mut effects.items {
                match effect {
                    photocraft_doc::Effect::PatternOverlay { name, id, .. } => capture_pattern(name, id),
                    photocraft_doc::Effect::Stroke(stroke) => {
                        if let photocraft_doc::FxPaint::Pattern { name, id, .. } = &mut stroke.paint {
                            capture_pattern(name, id);
                        }
                    }
                    photocraft_doc::Effect::BevelEmboss(bevel) => {
                        if let Some(texture) = &mut bevel.texture {
                            capture_pattern(&mut texture.name, &mut texture.id);
                        }
                    }
                    _ => {}
                }
            }
            let style = crate::CopiedStyle {
                effects,
                blend: l.blend,
                opacity: l.opacity,
                fill: l.fill_opacity,
                advanced: l.advanced,
                blend_if: l.blend_if.clone(),
                excluded_channels: l.excluded_channels,
                mode: d.doc.mode,
                patterns,
                resolution_dpi: d.doc.resolution_dpi,
            };
            // Only the session clipboard changes. Share the document across this history step
            // so undo leaves the copied style available and preserves a clean file.
            crate::actions_cmds::before_action_edit(s);
            let st = s.active_mut().ok_or(EngineError::NoDocument)?;
            let from = st.history.row_id(st.history.past_len());
            st.history.set_current_layers(st.layer_target());
            st.history.record("Copy Style", st.doc.clone(), st.layer_target());
            st.trim_history();
            st.coalesce = None;
            crate::symmetry_cmds::state_made(st, from, st.symmetry.clone());
            st.bump_view_revision(st.at_saved_revision());
            *s.style_clipboard = Some(style);
            Ok(Value::Null)
        }),
        spec!(
            "layer.layerStyle.pasteLayerStyle",
            "Paste Layer Style",
            &["Layer", "Layer Style"],
            None,
            r##"{"layer":id?,"allowGroups":bool=true} (no layer: every selected layer but the Background; false skips groups, refusing if none remain)"##,
            |s| {
                has_layer(s)?;
                s.style_clipboard.as_ref().map(|_| ()).ok_or_else(|| "no layer style has been copied".into())
            },
            |s, p| {
                let allow_groups = match p.get("allowGroups") {
                    None | Some(Value::Null) => true,
                    Some(Value::Bool(value)) => *value,
                    Some(_) => {
                        return Err(EngineError::BadParams {
                            cmd: "layer.layerStyle.pasteLayerStyle".into(),
                            msg: "`allowGroups` must be true or false".into(),
                        });
                    }
                };
                let mut ids = style_targets(s, p, |_| true)?;
                if !allow_groups {
                    // Apply this after resolution: the shared helper keeps single targets verbatim.
                    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
                    ids.retain(|id| doc.layer(*id).is_some_and(|layer| !layer.is_group()));
                    if ids.is_empty() {
                        return Err(EngineError::Other("none of the selected layers can take this layer style change".into()));
                    }
                }
                let style = s.style_clipboard.as_ref().cloned().ok_or(EngineError::Other("no layer style has been copied".into()))?;
                // A client can write the public style clipboard directly.
                for (property, value) in [("opacity", style.opacity), ("fill opacity", style.fill)] {
                    if !(0.0..=1.0).contains(&value) {
                        return Err(EngineError::Other(format!("the copied layer style's {property} must be 0..1, not {value}")));
                    }
                }
                let mut fx = style.effects;
                s.edit("Paste Style", |doc, _| {
                    // A style copied from a document in another mode takes this one's colours.
                    let mode = doc.mode;
                    fx.items = std::mem::take(&mut fx.items).into_iter().map(|e| e.in_mode(mode)).collect();
                    // Pasted in Photoshop's canonical kind order whatever order the clipboard held
                    // (drop shadow last); same-kind instances keep their relative order.
                    photocraft_doc::sort_effects_canonical(&mut fx.items);
                    scale_pasted(&mut fx, size_percent(style.resolution_dpi, doc.resolution_dpi));
                    // Blend If's Gray range carries over to any mode; its channel ranges and the
                    // channel restrictions only to the mode they were set in.
                    let same_mode = style.mode == mode;
                    let blend_if = if same_mode {
                        style.blend_if.clone()
                    } else {
                        // Through `set`, which keeps the normalised form (no trailing full
                        // entries), so a full Gray range pastes as the default.
                        let mut gray = photocraft_doc::BlendIf::default();
                        gray.set(0, style.blend_if.get(0));
                        gray
                    };
                    for pat in &style.patterns {
                        crate::pattern_cmds::ensure_in_doc(doc, pat);
                    }
                    for id in ids {
                        background_to_layer(doc, id);
                        let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
                        l.effects = fx.clone();
                        // Pass Through is a group's mode: a group's style pastes onto other layers as
                        // Normal, as a merged group's Pass Through becomes Normal.
                        l.blend = if style.blend == photocraft_color::BlendMode::PassThrough && !l.is_group() {
                            photocraft_color::BlendMode::Normal
                        } else {
                            style.blend
                        };
                        l.opacity = style.opacity;
                        l.fill_opacity = style.fill;
                        l.advanced = style.advanced;
                        l.blend_if = blend_if.clone();
                        l.excluded_channels = if same_mode { style.excluded_channels } else { 0 };
                    }
                    Ok(())
                })?;
                Ok(Value::Null)
            }
        ),
        spec!("layer.layerStyle.hideAllEffects", "Hide All Effects", &["Layer", "Layer Style"], None, "{}", has_doc, |s, _| set_all_effects(s, false)),
        spec!("layer.layerStyle.showAllEffects", "Show All Effects", &[], None, "{}", has_doc, |s, _| set_all_effects(s, true)),
        spec!(
            "layer.layerMask.enabled",
            "Disable Layer Mask",
            &["Layer", "Layer Mask"],
            None,
            r##"{"layer":id?,"enabled":bool? (default: toggle)}"##,
            has_mask,
            |s, p| toggle_mask(s, p, "enabled")
        ),
        spec!(
            "layer.layerMask.linked",
            "Unlink Layer Mask",
            &["Layer", "Layer Mask"],
            None,
            r##"{"layer":id?,"linked":bool? (default: toggle)}"##,
            has_mask,
            |s, p| toggle_mask(s, p, "linked")
        ),
        spec!(
            "layer.rasterize.layer",
            "Layer",
            &["Layer", "Rasterize"],
            None,
            r##"{"layer":id?} (no layer: every selected layer it applies to)"##,
            has_layer,
            |s, p| rasterize(s, p, None)
        ),
        spec!("layer.rasterize.allLayers", "All Layers", &["Layer", "Rasterize"], None, "{}", has_doc, |s, _| rasterize_all(s)),
        spec!(
            "layer.rasterize.type",
            "Type",
            &["Layer", "Rasterize"],
            None,
            r##"{"layer":id?} (no layer: every selected layer it applies to)"##,
            has_layer,
            |s, p| rasterize(s, p, Some("type"))
        ),
        spec!(
            "layer.rasterize.fillContent",
            "Fill Content",
            &["Layer", "Rasterize"],
            None,
            r##"{"layer":id?} (no layer: every selected layer it applies to)"##,
            has_layer,
            |s, p| rasterize(s, p, Some("fill"))
        ),
        spec!(
            "layer.rasterize.smartObject",
            "Smart Object",
            &["Layer", "Rasterize"],
            None,
            r##"{"layer":id?} (no layer: every selected layer it applies to)"##,
            has_layer,
            |s, p| rasterize(s, p, Some("smart"))
        ),
        spec!("layer.delete.hiddenLayers", "Hidden Layers", &["Layer", "Delete"], None, "{}", can_delete_hidden_layers, |s, _| delete_hidden_layers(s)),
        spec!("file.scripts.deleteAllEmptyLayers", "Delete All Empty Layers", &["File", "Scripts"], None, "{}", has_doc, |s, _| delete_where(
            s,
            "Delete All Empty Layers",
            empty_layers,
            LastLayer::Keep,
            None
        )),
        spec!(
            "layer.ungroupLayers",
            "Ungroup Layers",
            &["Layer"],
            Some("Cmd+Shift+G"),
            r##"{"layer":id?}"##,
            |s| match active_layer(s)?.is_group() {
                true => Ok(()),
                false => Err("the active layer is not a group".into()),
            },
            ungroup
        ),
        spec!(
            "layer.hideLayers",
            "Hide Layers",
            &["Layer"],
            Some("Cmd+,"),
            r##"{"layer":id?} (shows them instead when every targeted layer is already hidden, so ⌘, toggles)"##,
            has_layer,
            hide_or_show
        ),
        spec!("layer.showLayers", "Show Layers", &[], None, r##"{"layer":id?}"##, has_layer, |s, p| set_visible(s, p, true)),
        spec!(
            "layer.toggleLockTransparency",
            "Lock Transparent Pixels",
            &[],
            Some("/"),
            r##"{"layer":id?} (toggles; several layers selected: locks them all unless every one is locked)"##,
            can_lock,
            toggle_lock_transparency
        ),
        spec!(
            "layer.showOnly",
            "Show Only This Layer",
            &[],
            None,
            r##"{"layer":id?} → {shownAlone} (⌥-click a layer's eye; again restores the other layers' visibility)"##,
            has_layer,
            show_only
        ),
    ]
}

#[cfg(test)]
mod delete_empty_last_layer_tests;
#[cfg(test)]
mod delete_empty_locked_tests;
#[cfg(test)]
mod delete_empty_masked_styled_tests;
#[cfg(test)]
mod delete_empty_smart_object_tests;
#[cfg(test)]
#[path = "../layer_delete_hidden_lock_all_tests.rs"]
mod layer_delete_hidden_lock_all_tests;
#[cfg(test)]
#[path = "layer_from_background_modes_tests.rs"]
mod layer_from_background_modes_tests;
#[cfg(test)]
#[path = "layer_from_background_visible_tests.rs"]
mod layer_from_background_visible_tests;
mod stroke_band;
#[cfg(test)]
#[path = "extra_cmds/stroke_edge_alpha_tests.rs"]
mod stroke_edge_alpha_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
#[path = "visibility_history_tests.rs"]
mod visibility_history_tests;

#[cfg(test)]
#[path = "../layer_delete_hidden_active_tests.rs"]
mod layer_delete_hidden_active_tests;

#[cfg(test)]
#[path = "extra_cmds/stroke_nothing_tests.rs"]
mod stroke_nothing_tests;

#[cfg(test)]
#[path = "layer_from_background_history_tests.rs"]
mod layer_from_background_history_tests;

#[cfg(test)]
#[path = "copy_paste_style_history_tests.rs"]
mod copy_paste_style_history_tests;

#[cfg(test)]
#[path = "edit_paste_into_active_layer_tests.rs"]
mod edit_paste_into_active_layer_tests;

#[cfg(test)]
#[path = "edit_paste_into_copied_layer_tests.rs"]
mod edit_paste_into_copied_layer_tests;

#[cfg(test)]
#[path = "layer_from_background_dialog_tests.rs"]
mod layer_from_background_dialog_tests;

#[cfg(test)]
#[path = "edit_paste_into_canvas_edge_tests.rs"]
mod edit_paste_into_canvas_edge_tests;

#[cfg(test)]
#[path = "layer_show_only_history_name_tests.rs"]
mod layer_show_only_history_name_tests;

#[cfg(test)]
#[path = "layer_from_background_greyed_mode_tests.rs"]
mod layer_from_background_greyed_mode_tests;

#[cfg(test)]
mod stroke_behind_clear_tests;

#[cfg(test)]
#[path = "../layer_delete_hidden_clipped_tests.rs"]
mod layer_delete_hidden_clipped_tests;

#[cfg(test)]
#[path = "reveal_all_enabled_tests.rs"]
mod reveal_all_enabled_tests;

#[cfg(test)]
#[path = "paste_style_resolution_tests.rs"]
mod paste_style_resolution_tests;

#[cfg(test)]
#[path = "reveal_all_selection_tests.rs"]
mod reveal_all_selection_tests;

#[cfg(test)]
#[path = "reveal_all_fill_tests.rs"]
mod reveal_all_fill_tests;

#[cfg(test)]
#[path = "equalize_formula_tests.rs"]
mod equalize_formula_tests;
#[cfg(test)]
#[path = "equalize_native_channels_tests.rs"]
mod equalize_native_channels_tests;
