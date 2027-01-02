use photocraft_doc::Document;

use super::params::{layer_id, parse_path, path_json};
use super::paths::{is_work, resolve_path_for};
use super::shape::{refresh_shape, with_shape};
use super::{EngineError, LayerContent, LayerId, Path, Rect, Result, Session, Value, VectorMask, bad, json, vector};

#[cfg(test)]
#[path = "vector_mask_move_tests.rs"]
mod vector_mask_move_tests;

// ---------------------------------------------------------------------------
// Vector masks
// ---------------------------------------------------------------------------

pub(super) fn vector_mask_info(s: &Session, id: LayerId) -> Result<Value> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let l = d.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    Ok(match (&l.vector_mask, &l.content) {
        (Some(v), _) => {
            json!({ "layer": id.0, "path": path_json(&v.path), "enabled": v.enabled, "linked": v.linked, "density": v.density * 100.0, "feather": v.feather })
        }
        // A shape layer's path is its vector mask.
        (None, LayerContent::Shape(sh)) => {
            json!({ "layer": id.0, "path": path_json(&sh.path), "enabled": true, "linked": true, "shape": true, "density": sh.density * 100.0, "feather": sh.feather })
        }
        (None, _) => json!({ "layer": id.0, "vectorMask": null }),
    })
}

pub(super) fn vector_mask_add(s: &mut Session, p: &Value, from_path: bool) -> Result<Value> {
    const CMD: &str = "layer.vectorMask.add";
    let id = layer_id(s, p)?;
    let mut path = match p.get("path") {
        Some(v) => parse_path(v).map_err(|e| bad(CMD, e))?,
        None if from_path || p.get("name").is_some() => {
            let name = p.get("name").and_then(Value::as_str);
            // Never fall back to the layer's own path here.
            if is_work(name) {
                s.active().and_then(|d| d.doc.work_path.clone()).ok_or_else(|| EngineError::Other("no work path".into()))?
            } else {
                resolve_path_for(s, p)?
            }
        }
        None => Path::default(),
    };
    if p.get("hide").and_then(Value::as_bool).unwrap_or(false) {
        path.inverted = !path.inverted;
    }
    s.edit("Add Vector Mask", |doc, _| {
        let locked = doc.effective_locks(id).all;
        let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
        if matches!(l.content, LayerContent::Shape(_)) {
            return Err(EngineError::Other("a shape layer's path is already its vector mask".into()));
        }
        if locked {
            return Err(EngineError::Other(format!("layer \"{}\" is locked", l.name)));
        }
        crate::extra_cmds::background_to_layer(doc, id);
        doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?.vector_mask = Some(VectorMask::new(path));
        Ok(())
    })?;
    vector_mask_info(s, id)
}

pub(super) fn vector_mask_edit(s: &mut Session, p: &Value) -> Result<Value> {
    // The reference application names a change of only the density or only the feather after it (#31389); any
    // other edit, or both at once, keeps the command's name.
    let keys: Vec<&str> = p.as_object().map(|o| o.keys().map(String::as_str).filter(|k| !matches!(*k, "layer" | "coalesce")).collect()).unwrap_or_default();
    let label = match keys.as_slice() {
        ["density"] => "Vector Mask Density Change",
        ["feather"] => "Vector Mask Feather Change",
        _ => "Edit Vector Mask",
    };
    edit_vector_mask(s, p, label)
}

/// `layer.vectorMask.edit` with `p`, its history step named `label`.
fn edit_vector_mask(s: &mut Session, p: &Value, label: &str) -> Result<Value> {
    const CMD: &str = "layer.vectorMask.edit";
    let id = layer_id(s, p)?;
    let path = p.get("path").map(parse_path).transpose().map_err(|e| bad(CMD, e))?;
    // Same range as a pixel mask's feather (`layer.layerMask.edit`), checked before any edit (#4201).
    let feather = p
        .get("feather")
        .map(|v| {
            v.as_f64()
                .filter(|n| n.is_finite() && (0.0..=1000.0).contains(n))
                .map(|n| n as f32)
                .ok_or_else(|| bad(CMD, "`feather` must be a finite number within 0..1000"))
        })
        .transpose()?;
    let density = p
        .get("density")
        .map(|v| {
            v.as_f64()
                .filter(|n| n.is_finite() && (0.0..=100.0).contains(n))
                .map(|n| (n / 100.0) as f32)
                .ok_or_else(|| bad(CMD, "`density` must be a finite number within 0..100 (%)"))
        })
        .transpose()?;
    // A shape layer's path is its vector mask (Photoshop's Properties › Masks): Density and
    // Feather soften its fill; the path itself is edited with the shape and path commands.
    if s.active().and_then(|d| d.doc.layer(id)).is_some_and(|l| matches!(l.content, LayerContent::Shape(_)) && l.vector_mask.is_none()) {
        if let Some(k) = ["path", "enabled", "linked", "invert"].into_iter().find(|k| p.get(*k).is_some()) {
            return Err(bad(CMD, format!("`{k}`: a shape layer's vector mask is its path; only `density` and `feather` apply")));
        }
        if density.is_none() && feather.is_none() {
            return vector_mask_info(s, id);
        }
        with_shape(s, id, label, |sh, _| {
            if let Some(d) = density {
                sh.density = d;
            }
            if let Some(f) = feather {
                sh.feather = f;
            }
            Ok(())
        })?;
        return vector_mask_info(s, id);
    }
    s.edit(label, |doc, _| {
        let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
        // Only these two were measured, and only for the layer's own Lock All (#31392).
        if l.locks.all && (density.is_some() || feather.is_some()) {
            return Err(EngineError::Other(format!("layer \"{}\" is locked", l.name)));
        }
        let vm = l.vector_mask.as_mut().ok_or_else(|| EngineError::Other("layer has no vector mask".into()))?;
        if let Some(pth) = path {
            vm.path = pth;
        }
        if let Some(b) = p.get("enabled").and_then(Value::as_bool) {
            vm.enabled = b;
        }
        if let Some(b) = p.get("linked").and_then(Value::as_bool) {
            vm.linked = b;
        }
        if let Some(d) = density {
            vm.density = d;
        }
        if let Some(f) = feather {
            vm.feather = f;
        }
        if let Some(b) = p.get("invert").and_then(Value::as_bool)
            && b
        {
            vm.path.inverted = !vm.path.inverted;
        }
        Ok(())
    })?;
    vector_mask_info(s, id)
}

/// The result of dropping a real vector mask on a measured target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VectorMaskDropTarget {
    EmptyMask,
    ExistingMask,
    ShapePath,
}

/// Classifies the same targets for the Layers drop highlight and the headless command.
pub fn vector_mask_drop_target(doc: &Document, from: LayerId, to: LayerId) -> Option<VectorMaskDropTarget> {
    if from == to || doc.is_background(to) || doc.effective_locks(from).all || doc.layer(from)?.vector_mask.is_none() {
        return None;
    }
    let layer = doc.layer(to)?;
    let locks = doc.effective_locks(to);
    if locks.all || layer.frame.is_some() {
        return None;
    }
    match &layer.content {
        LayerContent::Shape(_) if !locks.pixels => Some(VectorMaskDropTarget::ShapePath),
        LayerContent::Shape(_) => None,
        // Every other layer takes a vector mask, as `layer.vectorMask.add` does (#20646).
        _ => Some(if layer.vector_mask.is_some() { VectorMaskDropTarget::ExistingMask } else { VectorMaskDropTarget::EmptyMask }),
    }
}

pub(super) fn vector_mask_move(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "layer.vectorMask.moveTo";
    let from = layer_id(s, p)?;
    let to = crate::commands::ops::mask_destination(s, p, CMD)?;
    let flag = |key: &str| {
        p.get(key).map(|value| value.as_bool().ok_or_else(|| bad(CMD, format!("`{key}` must be a boolean")))).transpose().map(|value| value.unwrap_or(false))
    };
    let copy = flag("copy")?;
    let replace = flag("replace")?;
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let target = vector_mask_drop_target(doc, from, to).ok_or_else(|| bad(CMD, "the vector mask cannot be dropped on that layer"))?;
    if target != VectorMaskDropTarget::EmptyMask && !replace {
        return Err(bad(CMD, "replacing a vector mask or shape path requires `replace`"));
    }

    s.edit("Add Vector Mask", |doc, _| {
        let source = doc.layer_mut(from).ok_or(EngineError::NoLayer(from))?;
        let mask = if copy { source.vector_mask.clone() } else { source.vector_mask.take() }.ok_or_else(|| bad(CMD, "the source has no vector mask"))?;
        let layer = doc.layer(to).ok_or(EngineError::NoLayer(to))?;
        if let LayerContent::Shape(shape) = &layer.content {
            let mut shape = shape.clone();
            shape.path = mask.path;
            shape.live = None;
            shape.psd_raw = None;
            refresh_shape(doc, &mut shape);
            doc.layer_mut(to).ok_or(EngineError::NoLayer(to))?.content = LayerContent::Shape(shape);
        } else {
            doc.layer_mut(to).ok_or(EngineError::NoLayer(to))?.vector_mask = Some(mask);
        }
        Ok(())
    })?;
    Ok(json!({"layer": from.0, "to": to.0, "copy": copy}))
}

pub(super) fn vector_mask_delete(s: &mut Session, p: &Value) -> Result<Value> {
    let id = layer_id(s, p)?;
    s.edit("Delete Vector Mask", |doc, _| {
        let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
        // Only the layer's own Lock All: a lock its group holds was not measured (#30653).
        if l.locks.all {
            return Err(EngineError::Other(format!("layer \"{}\" is locked", l.name)));
        }
        l.vector_mask.take().map(|_| ()).ok_or_else(|| EngineError::Other("layer has no vector mask".into()))
    })?;
    Ok(Value::Null)
}

/// Layer › Rasterize › Vector Mask: multiplies the vector mask into the pixel mask. When a feather
/// (either mask's) or the pixel mask's density shapes the rendered edge, the pixel mask instead
/// becomes exactly what the compositor showed, with those settings baked in (#992).
pub(super) fn vector_mask_rasterize(s: &mut Session, p: &Value) -> Result<Value> {
    use photocraft_compose::masks::{combined_mask, feather_sigma};
    let id = layer_id(s, p)?;
    s.edit("Rasterize Vector Mask", |doc, _| {
        let area = doc.bounds();
        let depth = doc.depth;
        let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
        let soft = l.vector_mask.as_ref().is_some_and(|v| v.enabled)
            && (l.vector_mask.as_ref().is_some_and(|v| feather_sigma(v.feather) > 0.0)
                || l.mask.as_ref().is_some_and(|m| m.enabled && (feather_sigma(m.feather) > 0.0 || m.density < 1.0)));
        let shown = if soft { combined_mask(l, area) } else { None };
        let vm = l.vector_mask.take().ok_or_else(|| EngineError::Other("layer has no vector mask".into()))?;
        let mut mask = l.mask.take().unwrap_or_else(|| {
            let mut m = photocraft_doc::LayerMask::reveal_all();
            m.surface =
                photocraft_raster::Surface::with_default(photocraft_color::PixelFormat::new(photocraft_color::ColorMode::Grayscale, depth, false), &[1.0]);
            m
        });
        if let Some(shown) = shown {
            // Past the canvas the pixel mask keeps its own (density-applied) default, as below.
            let d = mask.surface.default_pixel().first().copied().unwrap_or(1.0);
            let mut surface = photocraft_raster::Surface::with_default(mask.surface.format(), &[1.0 - mask.density * (1.0 - d)]);
            surface.write_region(area, &shown.read_region(area));
            surface.prune();
            (mask.surface, mask.feather, mask.density) = (surface, 0.0, 1.0);
            l.mask = Some(mask);
            return Ok(());
        }
        let mut vals = vector::vector_mask_values(&vm, area);
        // Outside the canvas the vector mask is 0 unless it is empty/inverted; keep the old default there.
        let old = mask.surface.read_region(area);
        for (value, old) in vals.iter_mut().zip(old) {
            let product = old * *value;
            *value = product;
        }
        mask.surface.write_region(area, &vals);
        mask.surface.prune();
        l.mask = Some(mask);
        Ok(())
    })?;
    Ok(json!({ "layer": id.0 }))
}

/// Why Apply Vector Mask refuses `layer`, if it does. The kind comes first: a shape layer keeps
/// its path as its vector mask with `vector_mask` empty, so it gets the kind's refusal, not "no
/// vector mask".
fn apply_refusal(layer: &photocraft_doc::Layer) -> Result<()> {
    if !matches!(layer.content, LayerContent::Raster(_)) {
        let kind = layer.content.kind_name();
        return Err(EngineError::Other(format!("the vector mask of {} {kind} layer cannot be applied", layer.content.article())));
    }
    if layer.frame.is_some() {
        return Err(EngineError::Other("the vector mask of a frame cannot be applied".into()));
    }
    // Only the displayed frame would be baked: the others keep their pixels, and show them unmasked
    // once the playhead moves and the mask is gone.
    if layer.video.is_some() {
        return Err(EngineError::Other("the vector mask of a video layer cannot be applied".into()));
    }
    let vm = layer.vector_mask.as_ref().ok_or_else(|| EngineError::Other("layer has no vector mask".into()))?;
    if !vm.enabled {
        return Err(EngineError::Other("the vector mask is disabled".into()));
    }
    // Only the layer's own Lock All, as Delete does: a lock its group holds was not measured
    // (#30653); `paint_surface` refuses it with its own message.
    if layer.locks.all {
        return Err(EngineError::Other(format!("layer \"{}\" is locked", layer.name)));
    }
    // What `paint_surface` refuses once the command runs: pixels that are one of a generative
    // layer's variations, and a surface with no transparency to scale. Asked here too, so a call
    // that cannot bake is refused before dispatch drops a floating selection.
    if layer.generative.is_some() {
        return Err(EngineError::Other(crate::generative_cmds::PAINT_REFUSAL.into()));
    }
    if layer.surface().is_some_and(|surf| !surf.format().alpha) {
        return Err(EngineError::Other("the layer has no transparency to apply the vector mask to".into()));
    }
    // Effects laid out from the pixels would move with the new alpha: a vector mask that hides
    // the effects is not part of what they are built from, and an aligned Gradient Overlay spans
    // the bounds of the half-opaque pixels. With Transparency Shapes Layer off, the effects' and
    // the knockout's shape comes from the masks alone, so removing the vector mask would widen
    // it to the whole layer. Baking any of these would change the composite.
    if photocraft_compose::advanced::shapeless(layer) {
        return Err(EngineError::Other(
            "the vector mask of a layer whose effects or knockout it shapes (Transparency Shapes Layer off) cannot be applied".into(),
        ));
    }
    let live = |e: &&photocraft_doc::Effect| e.enabled();
    if layer.advanced.vector_mask_hides_effects && layer.effects.items.iter().any(|e| e.enabled()) {
        return Err(EngineError::Other("the vector mask of a layer whose effects it hides cannot be applied".into()));
    }
    if layer.effects.items.iter().filter(live).any(|e| matches!(e, photocraft_doc::Effect::GradientOverlay { gradient, .. } if gradient.align)) {
        return Err(EngineError::Other("the vector mask of a layer with an aligned Gradient Overlay cannot be applied".into()));
    }
    Ok(())
}

/// The pixels Apply scales, checked against the dense budget: where the surface differs from its
/// default pixel and, when that default is not clear and so shows everywhere, the canvas and the
/// whole area the vector mask can differ from its outside value in (the new default pixel takes
/// that value, so nothing the mask covers may stay outside the scaled pixels). The coverage built
/// over the canvas and these pixels is checked too: a path far larger than the pixels is built
/// across its whole extent.
fn apply_area(doc: &Document, layer: &photocraft_doc::Layer) -> Result<Rect> {
    let support = layer
        .vector_mask
        .as_ref()
        .filter(|vm| vm.enabled)
        .map_or(Rect::EMPTY, |vm| vector::feather::path_area(&vm.path, photocraft_compose::masks::feather_sigma(vm.feather)));
    let r = layer.surface().map_or(Rect::EMPTY, |surf| {
        let bounds = surf.content_bounds();
        if surf.default_is_clear() { bounds } else { bounds.union(&doc.bounds()).union(&support) }
    });
    let n = layer.surface().map_or(4, |surf| surf.channels() as u64);
    // Native samples and the mask's coverage over the area.
    crate::allocation::check_dense(r, n.saturating_mul(4).saturating_add(8), "applying the vector mask")?;
    // The coverage's planes over the part of the path's reach that lies in what it is built over.
    crate::allocation::check_dense(support.intersect(&doc.bounds().union(&r)), 12, "applying the vector mask")?;
    Ok(r)
}

/// What refuses Apply for the layer the call targets, asked before dispatch drops a floating
/// selection: a refused Apply leaves the piece floating, with no Move step (#13169). Besides
/// [`apply_refusal`], the pixel locks the layer is under (its own, its group's) and the dense
/// budget, which the command meets later. Judged on the document as it is once the piece is
/// placed ([`crate::float_cmds::displayed`]), as the command will see it.
pub(crate) fn vector_mask_apply_refusal(s: &Session, p: &Value) -> Result<()> {
    let Some(st) = s.active() else { return Ok(()) };
    let id = layer_id(s, p)?;
    let dropped = crate::float_cmds::displayed(st, (0, 0));
    let doc: &Document = dropped.as_ref().unwrap_or(&st.doc);
    let Some(layer) = doc.layer(id) else { return Ok(()) };
    apply_refusal(layer)?;
    crate::commands::check_pixels_unlocked(doc, id)?;
    apply_area(doc, layer).map(|_| ())
}

/// Apply Vector Mask: multiplies the pixels' alpha by the vector mask as the compositor shows it,
/// density and feather included, then removes the vector mask in one step. A layer mask stays as
/// it was. Measured in the reference on pixel layers; every other kind of layer, a frame, a
/// disabled vector mask, the layer's own Lock All, a generative or video layer, a surface without
/// transparency, a mask that hides the layer's effects, an aligned Gradient Overlay and effects or
/// a knockout with Transparency Shapes Layer off are refused with a reason (#31380).
pub(super) fn vector_mask_apply(s: &mut Session, p: &Value) -> Result<Value> {
    let id = layer_id(s, p)?;
    s.edit("Apply Vector Mask", |doc, _| {
        let layer = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
        apply_refusal(layer)?;
        // Before any coverage is built: a locked layer is refused without that work.
        crate::commands::check_pixels_unlocked(doc, id)?;
        let r = apply_area(doc, layer)?;
        // The vector mask alone (a layer mask stays on the layer), over the canvas and any
        // off-canvas pixels: outside its area the result is only the mask's outside value.
        let mut vector_only = layer.clone();
        vector_only.mask = None;
        let doc_bounds = doc.bounds();
        let coverage = photocraft_compose::masks::combined_mask(&vector_only, doc_bounds.union(&r))
            .ok_or_else(|| EngineError::Other("the vector mask is disabled".into()))?;
        // Over the canvas alone, for the pixels on it (below); the same mask when `r` is on the canvas.
        let canvas_coverage = if doc_bounds.contains_rect(&r) { None } else { photocraft_compose::masks::combined_mask(&vector_only, doc_bounds) };
        let surf = crate::commands::paint_surface(doc, id, &Value::Null)?;
        let format = surf.format();
        if !format.alpha {
            return Err(EngineError::Other("the layer has no transparency to apply the vector mask to".into()));
        }
        let (n, alpha) = (format.channels(), format.mode.color_channels());
        if !r.is_empty() {
            let mut px = surf.read_region(r);
            let mut m = Vec::new();
            coverage.read_region_into(r, &mut m);
            // On the canvas the coverage is the compositor's own: built over the canvas alone, its
            // feather repeats the canvas edge instead of blurring against the off-canvas area.
            let canvas = r.intersect(&doc_bounds);
            if let Some(canvas_coverage) = canvas_coverage.as_ref().filter(|_| !canvas.is_empty()) {
                let mut on_canvas = Vec::new();
                canvas_coverage.read_region_into(canvas, &mut on_canvas);
                let (w, cw) = (r.width() as usize, canvas.width() as usize);
                for (row, vals) in on_canvas.chunks_exact(cw).enumerate() {
                    let at = (canvas.y0 - r.y0) as usize + row;
                    let from = at * w + (canvas.x0 - r.x0) as usize;
                    m[from..from + cw].copy_from_slice(vals);
                }
            }
            for (q, k) in px.chunks_exact_mut(n).zip(&m) {
                if let Some(a) = q.get_mut(alpha) {
                    *a *= k;
                }
            }
            if surf.default_is_clear() {
                surf.write_region(r, &px);
                surf.prune();
            } else {
                // The default pixel shows past `r` too, and a surface cannot change it in place:
                // build the surface again with the default's alpha taken to the mask's outside value
                // (the coverage's own default), so that band, and the rest of every edge tile, is
                // masked as the vector mask showed it. Everything outside `r` was the old default.
                let mut default = surf.default_pixel();
                let outside = coverage.default_pixel().first().copied().unwrap_or(1.0);
                if let Some(a) = default.get_mut(alpha) {
                    *a *= outside;
                }
                let mut masked = photocraft_raster::Surface::with_default(format, &default);
                masked.write_region(r, &px);
                masked.prune();
                *surf = masked;
            }
        }
        doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?.vector_mask = None;
        Ok(())
    })?;
    Ok(json!({ "layer": id.0 }))
}

/// `p` with `key` set (for alias commands).
pub(super) fn with(p: &Value, key: &str, v: Value) -> Value {
    let mut o = if p.is_object() { p.clone() } else { json!({}) };
    o[key] = v;
    o
}

pub(super) fn toggle_vector_mask(s: &mut Session, p: &Value, key: &str) -> Result<Value> {
    let id = layer_id(s, p)?;
    let cur = {
        let d = s.active().ok_or(EngineError::NoDocument)?;
        let vm = d.doc.layer(id).ok_or(EngineError::NoLayer(id))?.vector_mask.as_ref().ok_or_else(|| EngineError::Other("layer has no vector mask".into()))?;
        if key == "enabled" { vm.enabled } else { vm.linked }
    };
    let v = p.get(key).and_then(Value::as_bool).unwrap_or(!cur);
    let label = match (key, v) {
        ("enabled", true) => "Enable Vector Mask",
        ("enabled", false) => "Disable Vector Mask",
        (_, true) => "Link Vector Mask",
        (_, false) => "Unlink Vector Mask",
    };
    edit_vector_mask(s, &json!({ "layer": id.0, key: v }), label)
}

#[cfg(test)]
#[path = "../../vector_mask_toggle_history_tests.rs"]
mod vector_mask_toggle_history_tests;

#[cfg(test)]
#[path = "../../vector_mask_density_history_tests.rs"]
mod vector_mask_density_history_tests;

#[cfg(test)]
#[path = "../../vector_mask_apply_tests.rs"]
mod vector_mask_apply_tests;
