use photocraft_color::SampleType;

use super::manage::multichannel_document;
use super::planes::{channel_format, next_alpha_name, plane_surface, read_plane, tone};
use super::refs::{Blending, bad, doc_index, mask_plane, names_missing_layer, resolve_source, source_spec};
use super::targeting::{Target, is_channel_target, is_spot_target, target, target_of, target_surface};
use super::view::{ChannelTarget, RedoView, keep_view_for_undo_and_redo, view_before_step};
use super::{AlphaChannel, ColorMode, EngineError, Result, SelectionMode, Session, Value, json, sel};
use photocraft_color::blend::{BlendMode, blend_rgb};

// ---------------------------------------------------------------------------------------------
// Apply Image / Calculations

/// Whether `v` sits on a whole 8-bit level, within the 1e-3-of-a-level tolerance of
/// [`Blending::apply_truncated_at_8bit`]: the measured case (#14490) divides whole levels, while
/// a merged composite or a vector-mask plane can carry fractions through an 8-bit document.
fn whole_level_at_8bit(v: f32) -> bool {
    let level = f64::from(v) * 255.0;
    (level - level.round()).abs() <= 1e-3
}

pub(super) fn apply_image(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "image.applyImage";
    let blending = Blending::parse(p).map_err(|e| bad(cmd, e))?;
    let opacity = p.get("opacity").and_then(Value::as_f64).unwrap_or(100.0).clamp(0.0, 100.0) as f32 / 100.0;
    let preserve = p.get("preserveTransparency").and_then(Value::as_bool).unwrap_or(false);
    let src_spec = source_spec(p, "source", "source").unwrap_or_else(|| json!({}));
    // A composite's planes are in its own document's mode, which may not be the target's.
    let (src_fmt, src_doc_mode) =
        s.documents().get(doc_index(s, &src_spec, "document")?).map(|d| (d.doc.pixel_format(), d.doc.mode)).ok_or(EngineError::NoDocument)?;
    let src_mode = src_fmt.mode;
    // A source layer name the document lacks: one step that changes nothing, as the reference
    // records it (#14506). The rest of the source is still checked.
    if names_missing_layer(s, &src_spec)? {
        let mut rest = src_spec.clone();
        if let Some(fields) = rest.as_object_mut() {
            fields.remove("layer");
        }
        resolve_source(s, &rest, cmd, false)?.check_channel()?;
        // The mask is checked as on the normal path, so a bad mask selector is still refused.
        mask_plane(s, p, cmd)?;
        s.edit("Apply Image", |_, _| Ok(()))?;
        return Ok(Value::Null);
    }
    // A CMYK composite reaches a channel or a layer mask as its luminosity, as Calculations reads
    // it: its planes are ink, and an average of their tones would leave Black alone light gray.
    let src = resolve_source(s, &src_spec, cmd, src_mode == ColorMode::Cmyk && (is_channel_target(p) || target_of(p) == Target::Mask))?;
    src.refuse_merged_transparency_on_background(cmd)?;
    let mask = mask_plane(s, p, cmd)?;
    let layer = s.active().and_then(|d| d.active_layer);
    // With only some colour channels targeted each one is a plane of its own.
    let color_targets = crate::color_channels::target(s, p)?;
    let p = p.clone();
    let edit = move |doc: &mut photocraft_doc::Document, _: &mut Option<photocraft_doc::LayerId>, _: &crate::jobs::JobCtx| {
        let (p, src) = (&p, src.planes(cmd)?);
        let area = doc.bounds();
        let selection = doc.selection.as_ref().map(|m| sel::mask_from_surface(Some(m), area));
        let weight = |i: usize| opacity * mask.as_ref().map_or(1.0, |m| m[i]) * selection.as_ref().map_or(1.0, |m| m[i]);
        let mask_target = target_of(p) == Target::Mask;
        if is_channel_target(p) || mask_target {
            // A grayscale target gets one plane: a CMYK composite's luminosity (above), the average of
            // another composite's planes.
            let srcp =
                if src.len() == 1 { src[0].clone() } else { (0..src[0].len()).map(|i| src.iter().map(|pl| pl[i]).sum::<f32>() / src.len() as f32).collect() };
            let spot = is_spot_target(doc, p);
            let ink = |v: f32| if spot { 1.0 - v } else { v };
            let (surf, _) = target_surface(doc, layer, p)?;
            let base = read_plane(surf, area);
            let out: Vec<f32> = base
                .iter()
                .enumerate()
                .map(|(i, &b)| {
                    let b = ink(b);
                    ink(b + (blending.apply(b, srcp[i]) - b) * weight(i))
                })
                .collect();
            if mask_target {
                // A layer mask keeps its default (reveal or hide) outside the canvas.
                if surf.channels() != 1 {
                    return Err(EngineError::Other("the layer mask is not a grayscale surface".into()));
                }
                surf.write_region(area, &out);
                surf.prune();
            } else {
                *surf = plane_surface(&out, area, surf.format());
            }
            return Ok(());
        }
        let id = layer.ok_or_else(|| EngineError::Other("no active layer".into()))?;
        // Lock Transparent Pixels works as Preserve Transparency, ticked or not.
        let preserve = preserve || doc.effective_locks(id).transparency;
        let fmt = doc.pixel_format();
        // The document's own mode, read before `paint_surface` borrows the doc: the pixel format
        // folds Indexed and Multichannel to Rgb, and only plain RGB was measured (#14490).
        let doc_mode = doc.mode;
        // A fully locked or pixel-locked layer still takes the image, as in the reference
        // application, and keeps its transparency as with Preserve transparency. A lock that comes
        // from a group around it still refuses, through `paint_surface`.
        let own = doc.layer(id).map(|l| l.locks).unwrap_or_default();
        let groups = doc.path_of(id).map_or_else(Default::default, |p| doc.locks_at(p.get(..p.len().saturating_sub(1)).unwrap_or_default()));
        let locked = (own.pixels || own.all) && !(groups.pixels || groups.all);
        let preserve = preserve || locked;
        let surf = if locked {
            doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?.surface_mut().ok_or_else(|| EngineError::Other("not a pixel layer".into()))?
        } else {
            crate::commands::paint_surface(doc, id, &Value::Null)?
        };
        let sf = surf.format();
        if sf != fmt {
            return Err(EngineError::Other("the target layer's format doesn't match the document".into()));
        }
        let n = sf.channels();
        let colors = sf.mode.color_channels();
        // #14490: at 8 bit Apply Image truncates the Add/Subtract quotient instead of rounding it
        // to the nearest level. Nothing else is measured, so only that exact configuration takes
        // the new path: an RGB8 target and an RGB8 source DOCUMENT (the document's own mode, so
        // Indexed and Multichannel, whose pixels fold to Rgb, stay on the old path), Add or
        // Subtract with Offset 0, neither a mask nor a selection (even a full-weight one keeps
        // today's rounding), and only where the values actually blended are whole 8-bit levels:
        // inside an 8-bit document a merged composite still mixes layers in f32 (a layer at 50 %
        // opacity reaches the loop as 127.5/255) and a vector mask reads as coverage floats.
        // Calculations, 16 and 32 bit, the other colour modes, the blend modes and Scale with an
        // Offset stay as they are.
        let truncates = match blending {
            Blending::Add { offset, .. } | Blending::Subtract { offset, .. } => offset == 0.0,
            Blending::Mode(_) => false,
        } && sf.sample == SampleType::U8
            && doc_mode == ColorMode::Rgb
            && src_fmt.sample == SampleType::U8
            && src_doc_mode == ColorMode::Rgb
            && mask.is_none()
            && selection.is_none();
        // Darker Color / Lighter Color compare RGB luminosity; one plane takes Darken / Lighten.
        let whole = blending.whole_pixel().filter(|_| colors > 1 && color_targets.is_none_or(|t| t.len() >= colors));
        if whole.is_some() && sf.mode != ColorMode::Rgb {
            return Err(EngineError::Other(format!("Darker Color and Lighter Color need an RGB or one-channel target, not {:?}", sf.mode)));
        }
        let mut v = surf.read_region(area);
        for (i, px) in v.chunks_exact_mut(n).enumerate() {
            let base_a = if sf.alpha { px[colors].clamp(0.0, 1.0) } else { 1.0 };
            let w = weight(i);
            // Preserve Transparency leaves transparent pixels as they are.
            if w <= 0.0 || (preserve && base_a <= 0.0) {
                continue;
            }
            // Painted over the layer like a brush: the blend only acts where the layer has
            // pixels (where it is transparent the source shows as is), and the alpha grows by
            // source-over, so applying to an empty layer copies the source in any mode.
            let out_a = if preserve { base_a } else { w + base_a * (1.0 - w) };
            // Blended as tone, as Photoshop does: a CMYK layer's ink turns into tone and back
            // (Multiply darkens, so it adds ink). One plane (a channel, a mask) is a tone already.
            // A CMYK composite onto another mode darkens each tone by its Black, so Black
            // alone stays black.
            let k = if src_mode == ColorMode::Cmyk && sf.mode != ColorMode::Cmyk { src.get(3).map_or(1.0, |pl| tone(src_mode, pl[i])) } else { 1.0 };
            let top_of = |c: usize| if src.len() > 1 { tone(src_mode, src.get(c).unwrap_or(&src[0])[i]) * k } else { src[0][i] };
            // The truncation only replaces today's rounding where the blend is what lands on the
            // pixel: at full weight (opacity 100 %, no mask, no selection) and on an opaque
            // pixel, and only when every source sample blended here is a whole 8-bit level --
            // the measured reference divides whole levels, composites and mask planes can carry
            // fractions through an 8-bit document, and those cases are not measured (#14490).
            // Attenuated blends keep the old rounding as well.
            let lands_whole = truncates && w >= 1.0 && base_a >= 1.0 && (0..colors).all(|c| whole_level_at_8bit(top_of(c)));
            // The whole pixel comes from the side Darker / Lighter Color picks; channels never mix.
            let picked = whole.and_then(|m| {
                let base = [px.first()?, px.get(1)?, px.get(2)?].map(|&b| tone(sf.mode, b));
                Some(blend_rgb(m, base, [top_of(0), top_of(1), top_of(2)]))
            });
            for (c, b) in px[..colors].iter_mut().enumerate() {
                let top = top_of(c);
                let base = tone(sf.mode, *b);
                let applied = if lands_whole { blending.apply_truncated_at_8bit(base, top) } else { blending.apply(base, top) };
                let mixed = picked.and_then(|p| p.get(c).copied()).unwrap_or(applied);
                // With Preserve Transparency the colour takes the full blend and only the alpha
                // stays the layer's (a pixel at 50% alpha turns fully to the source in Normal).
                *b = tone(
                    sf.mode,
                    if preserve {
                        base + (mixed - base) * w
                    } else {
                        let blended = top + (mixed - top) * base_a;
                        (w * blended + base_a * (1.0 - w) * base) / out_a
                    },
                );
            }
            if sf.alpha {
                px[colors] = out_a;
            }
        }
        surf.write_region(area, &v);
        surf.prune();
        Ok(())
    };
    crate::jobs::edit_job(s, "Apply Image", edit, |()| Value::Null)
}

pub(super) fn calculations(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "image.calculations";
    let mut blending = Blending::parse(p).map_err(|e| bad(cmd, e))?;
    let opacity = p.get("opacity").and_then(Value::as_f64).unwrap_or(100.0).clamp(0.0, 100.0) as f32 / 100.0;
    let spec1 = source_spec(p, "source1", "source1").unwrap_or_else(|| json!({}));
    let spec2 = source_spec(p, "source2", "source2").unwrap_or_else(|| json!({}));
    let s1 = resolve_source(s, &spec1, cmd, true)?;
    let s2 = resolve_source(s, &spec2, cmd, true)?;
    // Darker Color and Lighter Color act like Normal only where that was measured (#14513): 8-bit
    // RGB and grayscale sources. Any other source keeps refusing them.
    if blending.whole_pixel().is_some() {
        for spec in [&spec1, &spec2] {
            let d = &s.documents().get(doc_index(s, spec, "document")?).ok_or(EngineError::NoDocument)?.doc;
            // The document's own mode, not its pixel format's, which folds Indexed and
            // Multichannel into RGB and Bitmap and Duotone into grayscale.
            if !matches!(d.mode, ColorMode::Rgb | ColorMode::Grayscale) || d.depth != SampleType::U8 {
                let name = p.get("blending").and_then(Value::as_str).unwrap_or_default().to_ascii_lowercase();
                return Err(bad(cmd, format!("unsupported blending `{name}`")));
            }
        }
        blending = Blending::Mode(BlendMode::Normal);
    }
    let mask = mask_plane(s, p, cmd)?;
    let p = p.clone();
    let work = move |_: &crate::jobs::JobCtx| {
        let (s1, s2) = (s1.planes(cmd)?.remove(0), s2.planes(cmd)?.remove(0));
        // Source 1 is blended onto Source 2.
        let blend = |(i, (&b, &t)): (usize, (&f32, &f32))| b + (blending.apply(b, t) - b) * opacity * mask.as_ref().map_or(1.0, |m| m[i]);
        Ok(s2.iter().zip(&s1).enumerate().map(blend).collect::<Vec<f32>>())
    };
    crate::jobs::run(s, "Calculations", true, work, move |s, out| calculations_result(s, &p, &out))
}

/// Where the blended plane `out` of [`calculations`] goes: a channel, a document or the selection.
fn calculations_result(s: &mut Session, p: &Value, out: &[f32]) -> Result<Value> {
    let cmd = "image.calculations";
    let name = p.get("name").and_then(Value::as_str).map(str::to_string);
    match p.get("result").and_then(Value::as_str).unwrap_or("newChannel") {
        "newChannel" => {
            let before = view_before_step(s);
            let i = s.edit("Calculations", |doc, _| {
                super::limit::admit_channel(doc)?;
                let name = name.clone().unwrap_or_else(|| next_alpha_name(doc, "Alpha"));
                let area = doc.bounds();
                let fmt = channel_format(doc);
                doc.channels.push(AlphaChannel::new(name, plane_surface(out, area, fmt)));
                Ok(doc.channels.len() - 1)
            })?;
            // The new channel is targeted like New Channel does, and shown on its own: unlike New
            // Channel, a layer mask shown on the canvas goes away too.
            target(s, ChannelTarget::Alpha(i));
            if let Some(st) = s.active_mut() {
                st.channel_view.layer_mask = None;
            }
            // Undo targets and shows what was before, as after New Channel (#14683); redo targets and shows the new
            // channel again, as the command left it (#29235).
            if let Some(after) = s.active().map(|st| st.channel_view.clone()) {
                keep_view_for_undo_and_redo(s, before, RedoView::Whole(Box::new(after)));
            }
            Ok(json!({ "channel": i }))
        }
        "newDocument" => {
            // As the reference application (#14515): a Multichannel "Untitled-N" holding the
            // result as "Alpha 1", whose first history state is "Calculations".
            let like = s.active().ok_or(EngineError::NoDocument)?.doc.clone();
            let name =
                name.unwrap_or_else(|| crate::file_cmds::untitled_name("Untitled", |n| s.documents().iter().any(|d| d.doc.name == n) || s.held_open_named(n)));
            let d = multichannel_document(&name, &like, out);
            let i = s.add_unsaved_document(d);
            if let Some(st) = s.active_mut() {
                st.history.set_current_label("Calculations");
            }
            Ok(json!({ "document": i }))
        }
        "selection" => {
            let selected = s.edit("Calculations", |doc, _| {
                doc.selection = sel::combine(None, out, doc.bounds(), SelectionMode::Replace);
                Ok(doc.selection.is_some())
            })?;
            Ok(json!({ "selected": selected }))
        }
        other => Err(bad(cmd, format!("unknown result `{other}` (newChannel|newDocument|selection)"))),
    }
}

#[cfg(test)]
#[path = "apply_image_reference_fallbacks_tests.rs"]
mod apply_image_reference_fallbacks_tests;

#[cfg(test)]
#[path = "calculations_redo_view_tests.rs"]
mod calculations_redo_view_tests;
