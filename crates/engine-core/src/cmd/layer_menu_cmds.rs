//! Layer menu remnants: Layer Mask › Apply / From Transparency / Hide Selection, Mask All
//! Objects, Matting, Smart Objects › Stack Mode and Reveal in Finder, Layer Style › Blending
//! Options / Global Light / Create Layer / Scale Effects, Layer Content Options, and exporting
//! just the active layer (Quick Export as PNG, Export As).

use photocraft_algo::selection::Region;
use photocraft_color::{BlendMode, ColorMode, SampleType};
use photocraft_doc::{BlendIf, BlendRange, Document, Effect, Effects, Knockout, Layer, LayerContent, LayerId, LayerMask, SmartSource, StackMode};
use photocraft_geom::Rect;
use photocraft_raster::{Surface, from_rgba_into, to_rgba};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, explicit_layer, layer_param};
use crate::{EngineError, Result, Session};

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

fn other(msg: impl Into<String>) -> EngineError {
    EngineError::Other(msg.into())
}

fn num(p: &Value, key: &str, default: f32) -> f32 {
    p.get(key).and_then(Value::as_f64).map_or(default, |v| v as f32)
}

type Enabled = std::result::Result<(), String>;

fn active_layer(s: &Session) -> std::result::Result<&Layer, String> {
    let d = s.active().ok_or("no document open")?;
    d.active_layer.and_then(|id| d.doc.layer(id)).ok_or_else(|| "no active layer".into())
}

fn has_layer(s: &Session) -> Enabled {
    active_layer(s).map(|_| ())
}

fn can_mask_all_objects(s: &Session) -> Enabled {
    let layer = active_layer(s)?;
    let d = s.active().ok_or("no document open")?;
    if matches!(d.doc.mode, ColorMode::Indexed | ColorMode::Bitmap) {
        return Err("Mask All Objects is unavailable in Indexed Color and Bitmap modes".into());
    }
    if layer.is_group() || d.selected_layers().len() > 1 {
        return Err("Mask All Objects needs one layer other than a group or artboard".into());
    }
    Ok(())
}

fn has_raster(s: &Session) -> Enabled {
    let l = active_layer(s)?;
    if matches!(l.content, LayerContent::Raster(_)) {
        Ok(())
    } else {
        Err(format!("active layer is {} {} layer, not a pixel layer", l.content.article(), l.content.kind_name()))
    }
}

/// The Layer › Matting commands: a pixel layer that isn't the Background (#30578), as their menu entries have it.
fn can_matte(s: &Session) -> Enabled {
    has_raster(s)?;
    let layer = active_layer(s)?;
    if s.active().is_some_and(|d| d.doc.is_background(layer.id)) {
        return Err("the Background layer has no transparent edge to matte (Layer › New › Layer from Background makes it a normal layer)".into());
    }
    Ok(())
}

/// Remove Black Matte and Remove White Matte: [`can_matte`], and not with the Background among the selected layers,
/// whichever is active (#30604). Several ordinary pixel layers aren't measured and keep them on the active layer.
fn can_remove_matte(s: &Session) -> Enabled {
    can_matte(s)?;
    if s.active().is_some_and(|d| d.selected_layers().iter().any(|id| d.doc.is_background(*id))) {
        return Err("the Background layer is among the selected layers: select only the pixel layer".into());
    }
    Ok(())
}

fn can_mask_from_transparency(s: &Session) -> Enabled {
    has_raster(s)?;
    let d = s.active().ok_or("no document open")?;
    unlocked_for_transparency_mask(&d.doc, active_layer(s)?)
}

/// From Transparency's lock rule: the layer's own locks, not a group's.
fn unlocked_for_transparency_mask(doc: &Document, layer: &Layer) -> Enabled {
    // The Background's built-in transparency lock goes away when this command converts it.
    if layer.locks.pixels || layer.locks.all || (layer.locks.transparency && !doc.is_background(layer.id)) {
        return Err("the layer's pixels or transparency are locked".into());
    }
    Ok(())
}

/// From Transparency naming its layer is judged on that layer, not on the active one, as the run
/// is. `None` for other commands and calls that name no layer.
pub(crate) fn explicit_mask_from_transparency_enabled(s: &Session, id: &str, p: &Value) -> Option<Enabled> {
    if id != "layer.layerMask.fromTransparency" {
        return None;
    }
    let target = match explicit_layer(s, p) {
        Ok(target) => target?,
        Err(e) => return Some(Err(e.to_string())),
    };
    let doc = &s.active()?.doc;
    let Some(layer) = doc.layer(target) else {
        return Some(Err(format!("no layer with id {}", target.0)));
    };
    if !matches!(layer.content, LayerContent::Raster(_)) {
        return Some(Err(format!("the layer is {} {} layer, not a pixel layer", layer.content.article(), layer.content.kind_name())));
    }
    Some(unlocked_for_transparency_mask(doc, layer))
}

fn has_raster_with_mask(s: &Session) -> Enabled {
    has_raster(s)?;
    if active_layer(s)?.mask.is_some() { Ok(()) } else { Err("the layer has no layer mask".into()) }
}

/// [`can_matte`] that also needs an enabled layer mask. Color Decontaminate is for a layer
/// cut out with a layer mask (#27187), so it is greyed without an enabled one, as in the reference:
/// no mask, a disabled mask, or a vector mask alone (#27198).
fn has_raster_with_enabled_mask(s: &Session) -> Enabled {
    can_matte(s)?;
    has_raster_with_mask(s)?;
    if active_layer(s)?.mask.as_ref().is_some_and(|m| m.enabled) { Ok(()) } else { Err("the layer mask is disabled".into()) }
}

fn has_selection_layer(s: &Session) -> Enabled {
    has_layer(s)?;
    if s.active().is_some_and(|d| d.doc.selection.is_some()) { Ok(()) } else { Err("no selection".into()) }
}

fn has_doc(s: &Session) -> Enabled {
    s.active().map(|_| ()).ok_or_else(|| "no document open".into())
}

fn has_smart(s: &Session) -> Enabled {
    if matches!(active_layer(s)?.content, LayerContent::Smart(_)) { Ok(()) } else { Err("the active layer is not a smart object".into()) }
}

fn has_linked_smart(s: &Session) -> Enabled {
    let meta = &s.active().ok_or("no document open")?.doc.metadata;
    match &active_layer(s)?.content {
        // A file embedded in an opened PSD is kept as a `Linked` uuid, but has no file to show.
        LayerContent::Smart(sm) if !photocraft_io::linked::is_embedded(meta, &sm.source) => Ok(()),
        _ => Err("the active layer is not a linked smart object".into()),
    }
}

/// The active layer has an enabled effect. Also Scale Effects' check for a call that names its
/// `layer`, which keeps the check it had before the single-selection rule (#14993).
pub(crate) fn has_effects(s: &Session) -> Enabled {
    let l = active_layer(s)?;
    if l.effects.items.iter().any(Effect::enabled) { Ok(()) } else { Err("the layer has no layer effects".into()) }
}

/// Scale Effects: the active layer has effects and no other layer is selected. The reference
/// greys the entry while two or more layers are selected and never scales a multi-selection
/// (#14993).
fn scale_effects_enabled(s: &Session) -> Enabled {
    if s.active().is_some_and(|d| d.selected_layers().len() > 1) {
        return Err("Scale Effects needs a single selected layer".into());
    }
    has_effects(s)
}

fn has_content_options(s: &Session) -> Enabled {
    // Measured greyed with several layers selected: it would edit only the active one (#27155).
    if s.active().is_some_and(|d| d.selected_layers().len() > 1) {
        return Err("Layer Content Options needs a single selected layer".into());
    }
    let l = active_layer(s)?;
    // The layer's own Lock All only: a group's was not measured (#27154).
    if l.locks.all && matches!(l.content, LayerContent::Fill(_) | LayerContent::Shape(_)) {
        return Err("the layer is locked".into());
    }
    match l.content {
        // Adjustment, type and smart object layers are greyed in the reference (#27151).
        LayerContent::Fill(_) | LayerContent::Shape(_) | LayerContent::Filter(_) => Ok(()),
        _ => Err(format!("{} layers have no content options", l.content.kind_name())),
    }
}

// ---------- RGBA helpers ----------

/// Straight RGBA of `surf` over `r` (row-major).
fn read_rgba(surf: &Surface, r: Rect) -> Vec<[f32; 4]> {
    let fmt = surf.format();
    let n = fmt.channels();
    surf.read_region(r).chunks_exact(n).map(|q| to_rgba(&fmt, q)).collect()
}

fn write_rgba(surf: &mut Surface, r: Rect, px: &[[f32; 4]]) {
    let fmt = surf.format();
    let mut out = Vec::with_capacity(px.len() * fmt.channels());
    let mut enc = [0.0f32; 8];
    for q in px {
        let m = from_rgba_into(&fmt, *q, &mut enc);
        out.extend_from_slice(&enc[..m]);
    }
    surf.write_region(r, &out);
}

/// One history step editing the active raster layer's RGBA (content bounds grown by `grow`).
fn edit_rgba(s: &mut Session, label: &str, grow: i32, f: impl FnOnce(&mut Vec<[f32; 4]>, Rect)) -> Result<Value> {
    let id = layer_param(s, &Value::Null)?;
    s.edit(label, |doc, _| {
        let bounds = doc.bounds();
        let surf = crate::commands::paint_surface(doc, id, &Value::Null)?;
        let r = surf.content_bounds().inflate(grow).intersect(&bounds.inflate(grow));
        if r.is_empty() {
            return Ok(Value::Null);
        }
        let mut px = read_rgba(surf, r);
        f(&mut px, r);
        write_rgba(surf, r, &px);
        surf.prune();
        Ok(Value::Null)
    })
}

// ---------- layer masks ----------

/// The area Apply Layer Mask bakes: the pixels that differ from the surface's default pixel and,
/// when that default is not clear, the pixels the mask itself differs on. A pixel equal to a
/// non-clear default (a hole whitened by From Transparency) still needs its mask coverage baked.
fn bake_bounds(surf: &Surface, mask: &LayerMask) -> Rect {
    let r = surf.content_bounds();
    if surf.default_is_clear() { r } else { r.union(&mask.surface.content_bounds()) }
}

/// Layer › Layer Mask › Apply: multiply the pixels' alpha by the mask, then delete the mask.
/// A disabled mask cuts like an enabled one, as measured in the reference (#30521).
fn apply_mask(s: &mut Session, p: &Value) -> Result<Value> {
    let id = layer_param(s, p)?;
    s.edit("Apply Layer Mask", |doc, _| {
        // Readers of a disabled mask see it as all white. Undo brings it back disabled.
        if let Some(mask) = doc.layer_mut(id).and_then(|l| l.mask.as_mut()) {
            mask.enabled = true;
        }
        // Applying a feathered mask must bake the same softened coverage the compositor
        // displays. LayerMask::values_into accounts for density but not feather (#3044).
        let feathered = {
            let layer = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
            // The pixels are read over their bake bounds (distant tiles span the gaps between
            // them) as native samples, straight RGBA, the mask's coverage and the re-encoded
            // output; a feathered mask is also rendered over the canvas and those bounds.
            if let (Some(surf), Some(mask)) = (layer.surface(), layer.mask.as_ref()) {
                let r = bake_bounds(surf, mask);
                let n = surf.channels() as u64;
                crate::allocation::check_dense(r, n.saturating_mul(8).saturating_add(20), "applying the layer mask")?;
                if layer.mask.as_ref().is_some_and(|m| m.enabled && photocraft_compose::masks::feather_sigma(m.feather) > 0.0) {
                    crate::allocation::check_dense(doc.bounds().union(&r), 8, "applying the feathered layer mask")?;
                }
            }
            if layer.mask.as_ref().is_some_and(|m| m.enabled && photocraft_compose::masks::feather_sigma(m.feather) > 0.0) {
                // Do not bake an independent vector mask that remains attached after Apply.
                let mut mask_only = layer.clone();
                mask_only.vector_mask = None;
                // Cover off-canvas pixels too: outside its area the combined mask is only the
                // mask's default value, which would hide moved-off content (#3043).
                let area = match (layer.surface(), layer.mask.as_ref()) {
                    (Some(surf), Some(mask)) => doc.bounds().union(&bake_bounds(surf, mask)),
                    _ => doc.bounds(),
                };
                photocraft_compose::masks::combined_mask(&mask_only, area)
            } else {
                None
            }
        };
        let layer = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
        let mask = layer.mask.take().ok_or_else(|| other("the layer has no layer mask"))?;
        // Apply accepts the layer's own image-pixel lock alone. Let paint_surface enforce
        // inherited locks and the usual editing restrictions on the edit's working copy.
        let pixel_lock_only = layer.locks == (photocraft_doc::Locks { pixels: true, ..Default::default() });
        if pixel_lock_only {
            layer.locks.pixels = false;
        }
        let surf = crate::commands::paint_surface(doc, id, &Value::Null)?;
        let r = bake_bounds(surf, &mask);
        if !r.is_empty() {
            let mut px = read_rgba(surf, r);
            let mut m = Vec::new();
            if let Some(ref softened) = feathered {
                softened.read_region_into(r, &mut m);
            } else {
                mask.values_into(r, &mut m);
            }
            for (q, k) in px.iter_mut().zip(&m) {
                q[3] *= k;
            }
            write_rgba(surf, r, &px);
            surf.prune();
        }
        if pixel_lock_only {
            doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?.locks.pixels = true;
        }
        Ok(Value::Null)
    })
}

/// Layer › Layer Mask › From Transparency: the alpha becomes a layer mask and the pixels opaque,
/// over the whole canvas. Fully transparent pixels turn white, whatever the background colour (#30516).
/// With an effect laid out over the bounds of the layer or a group around it, or when the canvas
/// would take the layer past what Apply Layer Mask can bake, only the pixels within the layer's
/// bounds change.
fn mask_from_transparency(s: &mut Session, p: &Value) -> Result<Value> {
    let id = layer_param(s, p)?;
    s.edit("Add Layer Mask", |doc, _| {
        let (depth, canvas) = (doc.depth, doc.bounds());
        // Effects laid out over the bounds of the layer or a group around it (an aligned Gradient
        // Overlay) would stretch with a canvas-wide fill and change the picture.
        let path = doc.path_of(id).unwrap_or_default();
        let keep_bounds = (1..=path.len()).filter_map(|n| doc.layer_at(path.get(..n)?)).any(photocraft_compose::effects::spans_frame);
        let surf = crate::commands::paint_surface(doc, id, &Value::Null)?;
        // Masks are attached to layer coordinates, including pixels temporarily off-canvas.
        // Clipping to document bounds loses their alpha permanently when moved back (#3043).
        let mut r = surf.content_bounds();
        let fmt = surf.format();
        // The canvas beyond the layer's content is only made opaque and white when the layer, with
        // the canvas, stays one Apply Layer Mask can bake (distant tiles span the gaps between
        // pixels). Past that the layer turns white only within its own bounds, as with a spanning
        // effect.
        let apply_per_px = (fmt.channels() as u64).saturating_mul(8).saturating_add(20);
        let fits_apply = crate::allocation::check_dense(r.union(&canvas), apply_per_px, "adding the layer mask").is_ok();
        let outside = if surf.default_is_clear() {
            LayerMask::hide_all()
        } else {
            // A default pixel that is not clear is content too, although no tile stores it. Over
            // the canvas it moves into the mask; past a canvas too large to bake, it stays the
            // surface's default under a mask that shows it as it is.
            if fits_apply {
                r = r.union(&canvas);
            }
            LayerMask::reveal_all()
        };
        // This command holds the native samples and the mask's coverage as f32 over `r`.
        crate::allocation::check_dense(r, (fmt.channels() as u64).saturating_mul(4).saturating_add(4), "adding the layer mask")?;
        let fill_canvas = !keep_bounds && fits_apply;
        let mut mask = crate::commands::mask_at_depth(outside, depth)?;
        let white = photocraft_raster::from_rgba(&fmt, [1.0; 4]);
        // The layer's own channels, so that no colour goes through RGB and back.
        let mut px = crate::allocation::read_region(surf, r, "adding the layer mask")?;
        if fill_canvas {
            surf.fill_rect(canvas, &white);
        }
        if !r.is_empty() {
            let mut alpha = crate::allocation::capacity(px.len() / fmt.channels(), "adding the layer mask")?;
            for q in px.chunks_exact_mut(fmt.channels()) {
                // Without an alpha channel every pixel is opaque and the last sample is a colour.
                let a = if fmt.alpha { q[q.len() - 1] } else { 1.0 };
                alpha.push(a);
                if !fmt.alpha {
                    continue;
                }
                if a <= 0.0 {
                    q.copy_from_slice(&white);
                } else if let Some(a) = q.last_mut() {
                    *a = 1.0;
                }
            }
            mask.surface.write_region(r, &alpha);
            mask.surface.prune();
            surf.write_region(r, &px);
        }
        crate::extra_cmds::background_to_layer_for_mask(doc, id);
        doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?.mask = Some(mask);
        Ok(Value::Null)
    })
}

/// Layer › Layer Mask › Hide Selection: a mask that hides the selected area.
fn hide_selection(s: &mut Session, p: &Value) -> Result<Value> {
    let ids = crate::layer_multi_cmds::mask_targets(s, p)?;
    s.edit("Add Layer Mask", |doc, _| {
        let sel = doc.selection.clone().ok_or_else(|| other("no selection"))?;
        let bounds = doc.bounds();
        let mut v = sel.read_region(bounds);
        for x in &mut v {
            *x = 1.0 - *x;
        }
        let mut mask = crate::commands::mask_at_depth(LayerMask::reveal_all(), doc.depth)?;
        mask.surface.write_region(bounds, &v);
        mask.surface.prune();
        for id in ids {
            crate::commands::check_all_unlocked(doc, id)?;
            crate::extra_cmds::background_to_layer_for_mask(doc, id);
            doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?.mask = Some(mask.clone());
        }
        doc.selection = None;
        Ok(Value::Null)
    })
}

/// Layer › Mask All Objects: detects the main objects (the Select › Subject segmentation over the
/// layer, or the composite for non-pixel layers) and masks the layer to them. Photoshop makes one
/// group per object; here the objects share one mask.
fn mask_all_objects(s: &mut Session, p: &Value) -> Result<Value> {
    let id = layer_param(s, p)?;
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let doc = d.doc.clone();
    crate::commands::check_all_unlocked(&doc, id)?;
    let layer = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    let region: Option<Region> = match layer.surface() {
        Some(surf) if matches!(layer.content, LayerContent::Raster(_)) => {
            photocraft_algo::segment::subject::select_subject(&photocraft_algo::segment::SurfaceSampler(surf), doc.bounds())
        }
        _ => {
            struct Composite<'a>(&'a Document);
            impl photocraft_algo::segment::Sampler for Composite<'_> {
                fn rgba(&self, r: Rect) -> Vec<[f32; 4]> {
                    photocraft_compose::render(self.0, r).into_px()
                }
            }
            photocraft_algo::segment::subject::select_subject(&Composite(&doc), doc.bounds())
        }
    };
    let region = region.ok_or_else(|| other("no objects were found"))?;
    let bbox = region.bbox;
    s.edit("Mask All Objects", |doc, _| {
        let mut mask = crate::commands::mask_at_depth(LayerMask::hide_all(), doc.depth)?;
        let v: Vec<f32> = region.mask.iter().map(|m| f32::from(*m) / 255.0).collect();
        mask.surface.write_region(bbox, &v);
        mask.surface.prune();
        crate::extra_cmds::background_to_layer_for_mask(doc, id);
        doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?.mask = Some(mask);
        Ok(())
    })?;
    Ok(json!({"bounds": [bbox.x0, bbox.y0, bbox.width(), bbox.height()]}))
}

// ---------- matting ----------

/// Layer › Matting › Defringe: replace colours only within `width` of the outside
/// alpha edge with colours further inside. The alpha channel is never changed.
pub fn defringe(px: &mut [[f32; 4]], w: usize, h: usize, width: usize) {
    if w == 0 || h == 0 || w.checked_mul(h) != Some(px.len()) || width == 0 {
        return;
    }
    let Some(seeds) = defringe_seeds(px, w, h) else {
        return;
    };
    let dist = photocraft_algo::selection::edt(&seeds, w, h);
    if dist.len() != px.len() {
        return;
    }
    let mut known = defringe_sources(px, w, h, width, &seeds, &dist);
    if !known.iter().any(|&source| source) {
        return; // cannot invent a clean colour
    }
    propagate_defringe(px, w, h, width, &dist, &mut known);
}

fn defringe_seeds(px: &[[f32; 4]], w: usize, h: usize) -> Option<Vec<bool>> {
    // Identify the outside of each separate feathered region rather than using one
    // global minimum alpha (or treating every partly transparent pixel as an edge).
    // Regions are 4-connected pixels below the highest alpha in this buffer.
    let max_alpha = px.iter().map(|q| q[3]).fold(0.0_f32, f32::max);
    let core: Vec<bool> = px.iter().map(|q| q[3] >= max_alpha - 1e-6).collect();
    if core.iter().all(|&k| k) {
        return None; // uniformly opaque or translucent: no identifiable clean interior
    }
    let to_core = photocraft_algo::selection::edt(&core, w, h);
    if to_core.len() != px.len() {
        return None;
    }
    let mut visited = vec![false; px.len()];
    let mut seeds = vec![false; px.len()];
    for start in 0..px.len() {
        if core[start] || visited[start] {
            continue;
        }
        let region = flood_non_core_region(start, w, h, &core, &mut visited);
        let min_alpha = region.iter().map(|&i| px[i][3]).fold(1.0_f32, f32::min);
        if min_alpha <= 0.0 {
            // Every transparent pixel remains a boundary, even across a wide empty
            // area; preserving that behavior also retains distance-to-zero semantics.
            for &i in &region {
                if px[i][3] <= 0.0 {
                    seeds[i] = true;
                }
            }
        } else if region.iter().any(|&i| i % w == 0 || i / w == 0 || i % w + 1 == w || i / w + 1 == h) {
            // Cropped content bounds may have a soft edge on the buffer border without
            // zero-alpha pixels. Seed only its outermost edge; skip enclosed patches.
            let outermost = region.iter().filter(|&&i| px[i][3] <= min_alpha + 1e-6).map(|&i| to_core[i]).fold(0.0_f32, f32::max);
            for &i in &region {
                if px[i][3] <= min_alpha + 1e-6 && to_core[i] >= outermost - 1e-6 {
                    seeds[i] = true;
                }
            }
        }
    }
    seeds.iter().any(|&seed| seed).then_some(seeds)
}

fn flood_non_core_region(start: usize, w: usize, h: usize, core: &[bool], visited: &mut [bool]) -> Vec<usize> {
    let mut region = vec![start];
    visited[start] = true;
    let mut cursor = 0;
    while cursor < region.len() {
        let i = region[cursor];
        cursor += 1;
        let (x, y) = (i % w, i / w);
        for (nx, ny) in [(x.wrapping_sub(1), y), (x + 1, y), (x, y.wrapping_sub(1)), (x, y + 1)] {
            if nx >= w || ny >= h {
                continue;
            }
            let j = ny * w + nx;
            if !core[j] && !visited[j] {
                visited[j] = true;
                region.push(j);
            }
        }
    }
    region
}

fn defringe_sources(px: &[[f32; 4]], w: usize, h: usize, width: usize, seeds: &[bool], dist: &[f32]) -> Vec<bool> {
    let mut known: Vec<bool> = (0..px.len()).map(|i| px[i][3] > 0.01 && dist[i] > width as f32).collect();
    // Keep an interior source in every connected visible component. A distant
    // component may contain a known pixel while a nearby translucent island
    // has none; RGB cannot propagate through the intervening zero-alpha gap.
    // Use the same 8-neighbour connectivity as the propagation pass below.
    let mut visited_visible = vec![false; px.len()];
    for start in 0..px.len() {
        if px[start][3] <= 0.0 || visited_visible[start] {
            continue;
        }
        let component = flood_visible_component(start, w, h, px, &mut visited_visible);
        if component.iter().any(|&i| known[i]) {
            continue; // This component already has a clean, distant source.
        }
        let best_alpha = component.iter().filter(|&&i| !seeds[i] && px[i][3] > 0.01).map(|&i| px[i][3]).fold(0.0_f32, f32::max);
        if best_alpha <= 0.0 {
            continue; // Nothing eligible to borrow from in this component.
        }
        for i in component {
            if !seeds[i] && px[i][3] > 0.01 && px[i][3] >= best_alpha - 1e-6 {
                known[i] = true;
            }
        }
    }
    known
}

fn flood_visible_component(start: usize, w: usize, h: usize, px: &[[f32; 4]], visited: &mut [bool]) -> Vec<usize> {
    let mut component = vec![start];
    visited[start] = true;
    let mut cursor = 0;
    while cursor < component.len() {
        let i = component[cursor];
        cursor += 1;
        let (x, y) = (i % w, i / w);
        for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)] {
            let (nx, ny) = (x as i32 + dx, y as i32 + dy);
            if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
                continue;
            }
            let j = ny as usize * w + nx as usize;
            if px[j][3] > 0.0 && !visited[j] {
                visited[j] = true;
                component.push(j);
            }
        }
    }
    component
}

fn propagate_defringe(px: &mut [[f32; 4]], w: usize, h: usize, width: usize, dist: &[f32], known: &mut [bool]) {
    // Include faint but visible pixels, never alter fully transparent RGB, and never
    // propagate modifications past the specified distance.
    let mut todo: Vec<usize> = (0..px.len()).filter(|&i| px[i][3] > 0.0 && !known[i] && dist[i] <= width as f32).collect();
    while !todo.is_empty() {
        let mut next = Vec::new();
        let mut updates = Vec::new();
        for &i in &todo {
            let (x, y) = ((i % w) as i32, (i / w) as i32);
            let mut acc = [0.0f32; 3];
            let mut n = 0.0;
            for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)] {
                let (nx, ny) = (x + dx, y + dy);
                if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
                    continue;
                }
                let j = ny as usize * w + nx as usize;
                if known[j] {
                    for c in 0..3 {
                        acc[c] += px[j][c];
                    }
                    n += 1.0;
                }
            }
            if n > 0.0 {
                updates.push((i, acc.map(|v| v / n)));
            } else {
                next.push(i);
            }
        }
        if updates.is_empty() {
            break; // isolated fringe with no core colour nearby
        }
        for (i, c) in updates {
            px[i][..3].copy_from_slice(&c);
            known[i] = true;
        }
        todo = next;
    }
}

fn matting_defringe(s: &mut Session, p: &Value) -> Result<Value> {
    let width = num(p, "width", 1.0).clamp(1.0, 200.0).round() as usize;
    edit_rgba(s, "Defringe", 1, |px, r| defringe(px, r.width() as usize, r.height() as usize, width))
}

/// Remove Black / White Matte: un-premultiply colours that were composited over black or white.
fn remove_matte(s: &mut Session, white: bool) -> Result<Value> {
    let id = layer_param(s, &Value::Null)?;
    let label = if white { "Remove White Matte" } else { "Remove Black Matte" };
    s.edit(label, |doc, _| {
        let bounds = doc.bounds();
        let surf = crate::commands::paint_surface(doc, id, &Value::Null)?;
        let r = surf.content_bounds().intersect(&bounds);
        if r.is_empty() {
            return Ok(Value::Null);
        }
        let fmt = surf.format();
        let mut pixels = surf.try_read_region(r)?;
        for px in pixels.chunks_exact_mut(fmt.channels()) {
            let a = if fmt.alpha { px[fmt.mode.color_channels()] } else { 1.0 };
            let partial = a > 0.0 && a < 1.0;
            // An RGB round trip changes even untouched CMYK inks, including those hidden by zero alpha.
            if fmt.mode == ColorMode::Cmyk && !partial {
                continue;
            }
            let mut q = to_rgba(&fmt, px);
            if partial {
                for v in &mut q[..3] {
                    *v = if white { (*v - (1.0 - a)) / a } else { *v / a }.clamp(0.0, 1.0);
                }
            }
            from_rgba_into(&fmt, q, px);
        }
        surf.try_write_region(r, &pixels)?;
        surf.prune();
        Ok(Value::Null)
    })
}

/// Extracts the alpha channel of `surf` within bounds `r` into a GRAY8 surface,
/// preserving default alpha for unallocated tiles intersecting `r`.
fn decontamination_alpha(surf: &Surface, r: Rect) -> Surface {
    let mut alpha = Surface::new(photocraft_color::PixelFormat::GRAY8);
    let default_alpha = to_rgba(&surf.format(), &surf.default_pixel())[3].clamp(0.0, 1.0);
    if default_alpha > 0.0 {
        let shared = alpha.solid_tile(&[default_alpha]);
        for tc in r.tiles() {
            if surf.tile(tc).is_some() {
                continue;
            }
            let area = tc.rect().intersect(&r);
            if area == tc.rect() {
                alpha.put_tiles([(tc, shared.clone())]);
            } else {
                alpha.fill_rect(area, &[default_alpha]);
            }
        }
    }
    let mut converted = std::collections::HashMap::new();
    for (tc, tile) in surf.tiles() {
        let area = tc.rect().intersect(&r);
        if area.is_empty() {
            continue;
        }
        let key = std::sync::Arc::as_ptr(tile) as usize;
        if area == tc.rect()
            && let Some(shared) = converted.get(&key)
        {
            alpha.put_tiles([(*tc, std::sync::Arc::clone(shared))]);
            continue;
        }
        let values: Vec<u8> = read_rgba(surf, area).iter().map(|q| (q[3].clamp(0.0, 1.0) * 255.0).round() as u8).collect();
        alpha.write_interleaved(area, &values);
        if area == tc.rect()
            && let Some(shared) = alpha.tile(*tc)
        {
            converted.insert(key, shared.clone());
        }
    }
    alpha
}

/// Whether every pixel of `r` is fully opaque in `surf`, which has an alpha channel. At its own depth: in 8 bits an
/// almost opaque pixel of a 16-bit layer would count too.
fn is_opaque(surf: &Surface, r: Rect) -> bool {
    r.tiles().all(|tc| surf.read_region(tc.rect().intersect(&r)).chunks_exact(surf.channels()).all(|px| px.last().is_some_and(|a| *a >= 1.0)))
}

/// Color Decontaminate on an opaque layer with a layer mask (#27187): the colours the mask fully reveals spread over
/// the pixels it doesn't, inside the box around its non-zero pixels. `r` is the layer's content.
fn decontaminate_masked(surf: &Surface, mask: &Surface, r: Rect, radius: f32, amount: f32) -> Result<Surface> {
    // In 8-bit levels, as the values were measured, so a 16-bit mask takes the same box and revealed pixels.
    const LEVELS: photocraft_color::PixelFormat = photocraft_color::PixelFormat::GRAY8;
    // An 8-bit mask shares its tiles; a deeper one is looked at a tile at a time.
    let outline = || mask.tiles().fold(Rect::EMPTY, |all, (tc, _)| all.union(&mask.convert_region(LEVELS, tc.rect()).content_bounds()));
    // A mask that reveals what it never touched has no smaller box than the layer. Its value there counts in levels too.
    let untouched = mask.convert_region(LEVELS, Rect::EMPTY);
    let area = if untouched.default_pixel().iter().any(|v| *v > 0.0) { r } else { outline().intersect(&r) };
    const PURPOSE: &str = "decontaminating a masked layer";
    // The nearest revealed pixel of every pixel, and the mask's level at it.
    crate::allocation::check_dense(area, std::mem::size_of::<[i32; 2]>() as u64 + 1, PURPOSE)?;
    let mask = mask.convert_region(LEVELS, area);
    let mut near = crate::allocation::filled(area.width() as usize * area.height() as usize, [0; 2], PURPOSE)?;
    Ok(photocraft_algo::matting::spread_revealed_colors(surf, &mask, area, &mut near, radius, amount))
}

/// Layer › Matting › Color Decontaminate: fringe colours move toward nearby opaque colours
/// (the Select and Mask decontamination, driven by the layer's own alpha, or by its layer mask when
/// the layer is opaque). A masked layer with transparent pixels of its own was not measured and
/// keeps to its alpha.
fn color_decontaminate(s: &mut Session, p: &Value) -> Result<Value> {
    let amount = num(p, "amount", 100.0).clamp(0.0, 100.0);
    let radius = num(p, "radius", 4.0).clamp(1.0, 100.0);
    let id = layer_param(s, &Value::Null)?;
    s.edit("Color Decontaminate", |doc, _| {
        // A mask with a Feather or Density of its own was not measured: it counts as none here.
        let plain = |m: &&photocraft_doc::LayerMask| m.enabled && m.feather <= 0.0 && m.density >= 1.0;
        let mask = doc.layer(id).and_then(|l| l.mask.as_ref()).filter(plain).map(|m| m.surface.clone());
        let surf = crate::commands::paint_surface(doc, id, &Value::Null)?;
        let r = surf.content_bounds();
        if r.is_empty() || !surf.format().alpha {
            return Ok(());
        }
        if let Some(mask) = mask.filter(|_| is_opaque(surf, r)) {
            *surf = decontaminate_masked(surf, &mask, r, radius, amount)?;
            return Ok(());
        }
        let alpha = decontamination_alpha(surf, r);
        *surf = photocraft_algo::matting::decontaminate_surface(surf, &alpha, radius, amount);
        Ok(())
    })?;
    Ok(Value::Null)
}

// ---------- smart object stack modes ----------

/// Re-rendering reads a linked file from disk. An untrusted session's gate judges that path
/// first, so a refused file refuses the command rather than recording a mode it can't render
/// (#18298). Embedded contents, including a PSD's embedded linked data, need no read. Dispatch
/// asks this at admission, so a refusal leaves a floating selection floating, with no History step.
pub(crate) fn authorize_stack_mode(s: &Session, cmd: &str, p: &Value) -> Result<()> {
    if !cmd.starts_with("layer.smartObjects.stackMode.") {
        return Ok(());
    }
    let id = layer_param(s, p)?;
    let st = s.active().ok_or(EngineError::NoDocument)?;
    if let Some(LayerContent::Smart(sm)) = st.doc.layer(id).map(|l| &l.content) {
        crate::smart_cmds::authorize_source(s, cmd, &st.doc, &sm.source)?;
    }
    Ok(())
}

fn stack_mode(s: &mut Session, p: &Value, cmd: &str, mode: Option<StackMode>) -> Result<Value> {
    let id = layer_param(s, p)?;
    // The gate also runs at admission (before a floating selection drops); this covers direct calls.
    authorize_stack_mode(s, cmd, p)?;
    // The History state of a mode is named after the rendering, with the entry's label; None keeps its own (#18295).
    let name = mode.map_or_else(|| "Stack Mode: None".to_string(), |mode| format!("Rendering Image Stack {}", mode.label()));
    s.edit(&name, |doc, _| {
        let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
        let LayerContent::Smart(sm) = &mut l.content else {
            return Err(other("the active layer is not a smart object"));
        };
        sm.stack_mode = mode;
        crate::smart_cmds::refresh(doc, id)?;
        Ok(())
    })?;
    Ok(json!({"stackMode": mode.map(StackMode::id)}))
}

/// The Stack Mode entries need the smart object to be the only selected layer (#18294).
fn stack_mode_enabled(s: &Session) -> Enabled {
    crate::smart_cmds::unmixed(s)?;
    has_smart(s)?;
    if s.active().is_some_and(|d| d.selected_layers().len() > 1) { Err("more than one layer is selected".into()) } else { Ok(()) }
}

macro_rules! stack_spec {
    ($id:literal, $label:literal, $mode:expr) => {
        CommandSpec {
            id: concat!("layer.smartObjects.stackMode.", $id),
            label: $label,
            menu: &["Layer", "Smart Objects", "Stack Mode"],
            shortcut: None,
            params: r##"{"layer":id?}"##,
            enabled: stack_mode_enabled,
            run: |s, p| stack_mode(s, p, concat!("layer.smartObjects.stackMode.", $id), $mode),
            journal: true,
        }
    };
}

/// Native-only: show a linked smart object's file in the platform file manager.
fn reveal_in_finder(s: &mut Session, p: &Value) -> Result<Value> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let l = d.active_layer.and_then(|id| d.doc.layer(id)).ok_or_else(|| other("no active layer"))?;
    let LayerContent::Smart(sm) = &l.content else {
        return Err(other("the active layer is not a smart object"));
    };
    let SmartSource::Linked { path } = &sm.source else {
        return Err(other("embedded smart objects have no file to reveal"));
    };
    // The path is stored in the document: shown only when it would be followed.
    let file =
        crate::doc_path::resolve_in(path, d.link_path().map(std::path::Path::new)).map_err(|why| crate::doc_path::refusal("the linked file", path, why))?;
    reveal(&file.to_string_lossy(), p.get("dryRun").and_then(Value::as_bool).unwrap_or(false))
}

/// Show `path` in the platform file manager ([`reveal_command`] + [`spawn`]); `dry_run` answers
/// the program and arguments instead (tests). Shared by the smart-object command and the document
/// tab's Reveal in Finder (UI-217-6).
pub(crate) fn reveal(path: &str, dry_run: bool) -> Result<Value> {
    let (program, args) = reveal_command(path)?;
    if dry_run {
        return Ok(json!({"program": program, "args": args}));
    }
    ensure_folder(&program, &args)?;
    spawn(&program, &args)?;
    Ok(json!({"path": path}))
}

/// `xdg-open` opens whatever it is given in its default application, so it only gets a folder: a
/// linked path such as `tool.jar/a.png` would otherwise launch `tool.jar` instead of showing it.
fn ensure_folder(program: &str, args: &[String]) -> Result<()> {
    if program != "xdg-open" {
        return Ok(());
    }
    match args.first() {
        Some(dir) if std::path::Path::new(dir).is_dir() => Ok(()),
        Some(dir) => Err(other(format!("{dir} is not a folder, so it can't be shown in the file manager"))),
        None => Err(other("no folder to show in the file manager")),
    }
}

/// The file-manager invocation that selects `path` on this platform.
pub fn reveal_command(path: &str) -> Result<(String, Vec<String>)> {
    let (program, args) = reveal_command_on(std::env::consts::OS, path)?;
    Ok((system_program(program), args))
}

/// Windows tools run by full path: by bare name, Windows first looks in the app's own folder, so
/// an `explorer.exe` lying next to a portable PhotoCraft would start instead (#9666).
#[cfg(windows)]
fn system_program(program: &str) -> String {
    windows_root(std::env::var_os("SystemRoot")).join(format!("{program}.exe")).to_string_lossy().into_owned()
}

/// The Windows folder for the `SystemRoot` value `system_root`: `C:\Windows` when it is unset or
/// not an absolute path (a relative one would resolve against the working directory).
#[cfg(windows)]
pub(crate) fn windows_root(system_root: Option<std::ffi::OsString>) -> std::path::PathBuf {
    system_root.map(std::path::PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"))
}

#[cfg(not(windows))]
fn system_program(program: &str) -> String {
    program.to_string()
}

/// [`reveal_command`] on the platform `os` (a `std::env::consts::OS` value).
fn reveal_command_on(os: &str, path: &str) -> Result<(&'static str, Vec<String>)> {
    match os {
        // `--` ends the options: a path starting with `-` is not read as one.
        "macos" => Ok(("open", vec!["-R".into(), "--".into(), path.into()])),
        // Explorer splits `/select,` arguments at commas and reads quotes itself, so such a path
        // would select something else.
        "windows" if path.contains([',', '"']) => Err(other(format!("{path} can't be shown in Explorer: its path contains a comma or a quotation mark"))),
        // Keep the switch outside the path's quotes: Explorer parses its own command line.
        "windows" => Ok(("explorer", vec!["/select,".into(), path.replace('/', "\\")])),
        _ => {
            let parent = std::path::Path::new(path).parent().map_or_else(|| ".".to_string(), |p| p.to_string_lossy().into_owned());
            Ok(("xdg-open", vec![parent]))
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn spawn(program: &str, args: &[String]) -> Result<()> {
    std::process::Command::new(program).args(args).spawn().map(|_| ()).map_err(|e| other(format!("{program}: {e}")))
}

#[cfg(target_arch = "wasm32")]
fn spawn(_: &str, _: &[String]) -> Result<()> {
    Err(other("Reveal in Finder needs the desktop app"))
}

fn native(_: &Session) -> Enabled {
    if cfg!(target_arch = "wasm32") { Err("not available in the browser".into()) } else { Ok(()) }
}

// ---------- layer style ----------

fn blending_options(s: &mut Session, p: &Value) -> Result<Value> {
    let id = layer_param(s, p)?;
    super::enabled::check_layer_style_target(&s.active().ok_or(EngineError::NoDocument)?.doc, id)?;
    s.edit("Blending Options", |doc, _| apply_blending_options(doc, id, p))?;
    Ok(Value::Null)
}

/// Apply parsed blending settings inside the caller's document edit.
pub(crate) fn apply_blending_options(doc: &mut Document, id: LayerId, p: &Value) -> Result<()> {
    const CMD: &str = "layer.layerStyle.blendingOptions";
    let blend = match p.get("blend").and_then(Value::as_str) {
        Some(b) => Some(crate::commands::parse_blend(b).ok_or_else(|| bad(CMD, format!("unknown blend mode `{b}`")))?),
        None => None,
    };
    let opacity = p.get("opacity").and_then(Value::as_f64).map(|v| (v as f32 / 100.0).clamp(0.0, 1.0));
    let fill = p.get("fillOpacity").and_then(Value::as_f64).map(|v| (v as f32 / 100.0).clamp(0.0, 1.0));
    let mode = doc.mode;
    let blend_if = match p.get("blendIf") {
        None => None,
        Some(v) => Some(blend_if_entries(v, mode)?),
    };
    let adv = advanced_params(p, mode)?;
    let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
    if let Some(b) = blend {
        if b == BlendMode::PassThrough && !l.is_group() {
            return Err(bad(CMD, "Pass Through is for groups"));
        }
        l.blend = b;
    }
    if let Some(o) = opacity {
        l.opacity = o;
    }
    if let Some(f) = fill {
        l.fill_opacity = f;
    }
    match &blend_if {
        // `null`: Blend If back to the defaults.
        Some(None) => l.blend_if = BlendIf::default(),
        Some(Some(entries)) => {
            for (i, this, under) in entries {
                let [cur_this, cur_under] = l.blend_if.get(*i);
                l.blend_if.set(*i, [this.unwrap_or(cur_this), under.unwrap_or(cur_under)]);
            }
        }
        None => {}
    }
    adv.apply(l);
    Ok(())
}

/// The Advanced Blending parameters of `layer.layerStyle.blendingOptions`; `None` = keep.
#[derive(Default)]
struct AdvancedParams {
    knockout: Option<Knockout>,
    blend_interior: Option<bool>,
    blend_clipped: Option<bool>,
    transparency_shapes: Option<bool>,
    layer_mask_hides: Option<bool>,
    vector_mask_hides: Option<bool>,
    /// Excluded-channel bit mask (from `channels`).
    excluded: Option<u32>,
}

impl AdvancedParams {
    fn apply(&self, l: &mut Layer) {
        let a = &mut l.advanced;
        if let Some(k) = self.knockout {
            a.knockout = k;
        }
        let set = |dst: &mut bool, v: Option<bool>| {
            if let Some(v) = v {
                *dst = v;
            }
        };
        set(&mut a.blend_interior, self.blend_interior);
        set(&mut a.blend_clipped, self.blend_clipped);
        set(&mut a.transparency_shapes, self.transparency_shapes);
        set(&mut a.layer_mask_hides_effects, self.layer_mask_hides);
        set(&mut a.vector_mask_hides_effects, self.vector_mask_hides);
        if let Some(x) = self.excluded {
            l.excluded_channels = x;
        }
    }
}

/// Parse and validate the Advanced Blending keys (wrong types and unknown values are errors).
fn advanced_params(p: &Value, mode: ColorMode) -> Result<AdvancedParams> {
    const CMD: &str = "layer.layerStyle.blendingOptions";
    let flag = |key: &str| -> Result<Option<bool>> {
        match p.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Bool(b)) => Ok(Some(*b)),
            Some(v) => Err(bad(CMD, format!("{key}: expected true or false (got {v})"))),
        }
    };
    let knockout = match p.get("knockout") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(Knockout::from_name(s).ok_or_else(|| bad(CMD, format!("knockout: expected none, shallow or deep (got `{s}`)")))?),
        Some(v) => return Err(bad(CMD, format!("knockout: expected \"none\", \"shallow\" or \"deep\" (got {v})"))),
    };
    let excluded = match p.get("channels") {
        None | Some(Value::Null) => None,
        Some(Value::Array(a)) => {
            let n = mode.color_channels().max(1);
            if a.len() > n {
                return Err(bad(CMD, format!("channels: a {mode:?} document has {n} colour channel(s), got {}", a.len())));
            }
            let mut mask = 0u32;
            for (i, v) in a.iter().enumerate() {
                match v {
                    Value::Bool(true) => {}
                    Value::Bool(false) => mask |= 1 << i,
                    other => return Err(bad(CMD, format!("channels[{i}]: expected true or false (got {other})"))),
                }
            }
            Some(mask)
        }
        Some(v) => return Err(bad(CMD, format!("channels: expected a list of true/false per colour channel (got {v})"))),
    };
    Ok(AdvancedParams {
        knockout,
        blend_interior: flag("blendInteriorEffectsAsGroup")?,
        blend_clipped: flag("blendClippedLayersAsGroup")?,
        transparency_shapes: flag("transparencyShapesLayer")?,
        layer_mask_hides: flag("layerMaskHidesEffects")?,
        vector_mask_hides: flag("vectorMaskHidesEffects")?,
        excluded,
    })
}

/// One `blendIf` entry: (range index, This Layer, Underlying Layer); `None` = keep.
type BlendIfEntry = (usize, Option<BlendRange>, Option<BlendRange>);

/// Parse `blendIf`: `null` (reset) or one or more `{"channel", "thisLayer"?, "underlying"?}`.
fn blend_if_entries(v: &Value, mode: ColorMode) -> Result<Option<Vec<BlendIfEntry>>> {
    const CMD: &str = "layer.layerStyle.blendingOptions";
    let items: Vec<&Value> = match v {
        Value::Null => return Ok(None),
        Value::Array(a) => a.iter().collect(),
        Value::Object(_) => vec![v],
        _ => {
            return Err(bad(CMD, "blendIf: expected an object, a list of objects or null"));
        }
    };
    let mut out = Vec::with_capacity(items.len());
    for it in items {
        let ch = it.get("channel").unwrap_or(&Value::Null);
        let i = blend_if_channel(ch, mode).ok_or_else(|| bad(CMD, format!("blendIf: unknown channel {ch} for a {mode:?} document")))?;
        let range = |key: &str| -> Result<Option<BlendRange>> {
            match it.get(key) {
                None => Ok(None),
                Some(r) => blend_range(r).map(Some).ok_or_else(|| {
                    bad(
                        CMD,
                        format!("blendIf.{key}: expected [black, white] or [blackLow, blackHigh, whiteLow, whiteHigh], 0..255, each low value no greater than its high value (got {r})"),
                    )
                }),
            }
        };
        out.push((i, range("thisLayer")?, range("underlying")?));
    }
    Ok(Some(out))
}

/// Blend If channel → range index: 0 = Gray, then the mode's colour channels in order. A
/// grayscale document's Gray is its one channel (the PSD spec marks the composite entry
/// irrelevant there).
fn blend_if_channel(v: &Value, mode: ColorMode) -> Option<usize> {
    let n = mode.color_channels();
    if let Some(i) = v.as_u64() {
        return usize::try_from(i).ok().filter(|i| *i <= n);
    }
    let name = v.as_str().unwrap_or("gray").to_ascii_lowercase();
    let names: &[&str] = match mode {
        ColorMode::Rgb | ColorMode::Indexed => &["red", "green", "blue"],
        ColorMode::Cmyk => &["cyan", "magenta", "yellow", "black"],
        ColorMode::Lab => &["lightness", "a", "b"],
        _ => &[],
    };
    if name == "gray" || name == "grey" {
        return Some(usize::from(n == 1));
    }
    names.iter().position(|c| *c == name).map(|i| i + 1)
}

/// `[black, white]` (unsplit) or `[blackLow, blackHigh, whiteLow, whiteHigh]`, each 0..=255, with
/// each point's low half no greater than its high half. The black and white points may cross.
fn blend_range(v: &Value) -> Option<BlendRange> {
    let a = v.as_array()?;
    let n: Vec<u8> = a.iter().map(|x| x.as_f64().filter(|f| (0.0..=255.0).contains(f)).map(|f| f.round() as u8)).collect::<Option<_>>()?;
    let q = match n.as_slice() {
        [b, w] => [*b, *b, *w, *w],
        [a, b, c, d] => [*a, *b, *c, *d],
        _ => return None,
    };
    (q[0] <= q[1] && q[2] <= q[3]).then(|| BlendRange::from_bytes(q))
}

/// Why Global Light is greyed in a document whose only layer is the Background. Scripts and automation keep this text;
/// the app shows it in the interface language.
pub const GLOBAL_LIGHT_BACKGROUND_ONLY: &str = "the document has only the Background layer";

/// Global Light is greyed in a document whose only layer is the Background (#14681): with any other
/// layer it is available, even with the Background active and no effects. With no document open it
/// is available and sets the default for new documents (#14682).
fn global_light_enabled(s: &Session) -> Enabled {
    let background_only = s.active().is_some_and(|d| matches!(d.doc.layers.as_slice(), [only] if d.doc.is_background(only.id)));
    if background_only { Err(GLOBAL_LIGHT_BACKGROUND_ONLY.into()) } else { Ok(()) }
}

fn global_light(s: &mut Session, p: &Value) -> Result<Value> {
    let in_document = s.active().is_some();
    let current = s.active().map_or_else(|| crate::prefs::normalize_global_light(s.prefs().global_light), |st| st.doc.global_light);
    let light = global_light_params(current, p)?;
    if in_document {
        s.edit("Global Light", |doc, _| {
            doc.global_light = light;
            Ok(())
        })?;
    } else {
        // No document open: set the Global Light that new documents start with (#14682).
        s.prefs.edit(|prefs| prefs.global_light = light);
    }
    Ok(json!({"angle": light.angle, "altitude": light.altitude}))
}

pub(crate) fn global_light_params(cur: photocraft_doc::effects::GlobalLight, p: &Value) -> Result<photocraft_doc::effects::GlobalLight> {
    // Read as f64 and reject what f32 can't hold: 1e39 would become inf, and rem_euclid NaN.
    let f32_param = |key: &str, default: f32| match p.get(key).and_then(Value::as_f64) {
        None => Ok(default),
        Some(v) if v.is_finite() && v.abs() <= f64::from(f32::MAX) => Ok(v as f32),
        Some(_) => Err(bad("layer.layerStyle.globalLight", format!("{key} must be a finite number"))),
    };
    let raw_angle = f32_param("angle", cur.angle)?;
    let altitude = f32_param("altitude", cur.altitude)?.clamp(0.0, 90.0);
    let mut angle = (raw_angle + 180.0).rem_euclid(360.0) - 180.0;
    if angle == -180.0 && raw_angle > 0.0 {
        angle = 180.0;
    }
    Ok(photocraft_doc::effects::GlobalLight { angle, altitude })
}

fn scale_effects(s: &mut Session, p: &Value) -> Result<Value> {
    // Scripts and JSON can pass more than the dialog maximum (#14989).
    let pct = p.get("scale").and_then(Value::as_f64).unwrap_or(100.0).max(1.0);
    // Without a `layer` param it acts on the selection, which must be a single layer (#14993).
    if explicit_layer(s, p)?.is_none() {
        scale_effects_enabled(s).map_err(EngineError::Other)?;
    }
    let id = layer_param(s, p)?;
    // At 100 % nothing changes: the reference adds no history state, so the document stays
    // unmodified and keeps the layer's preserved PSD effects block (#14991).
    if pct == 100.0 {
        let d = s.active().ok_or(EngineError::NoDocument)?;
        d.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
        return Ok(Value::Null);
    }
    s.edit("Scale Effects", |doc, _| {
        let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
        crate::image_cmds::scale_effects_rounded(&mut l.effects, pct);
        Ok(())
    })?;
    Ok(Value::Null)
}

/// Dragging a layer's fx onto another layer in the Layers panel: all its effects (or just the one
/// at `effect`) move there, or with `copy` are copied. Moving all effects replaces the target's
/// style, as pasting a layer style does. A single effect is added to the target's; for a kind a
/// layer holds only one of, it replaces the target's effect of that kind (#16909).
fn transfer_effects(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "layer.layerStyle.transferEffects";
    let id_of = |key: &str| p.get(key).and_then(Value::as_u64).map(LayerId).ok_or_else(|| bad(CMD, format!("`{key}` must be a layer id")));
    let from = id_of("from")?;
    let to = id_of("to")?;
    if from == to {
        return Err(bad(CMD, "the effects are already on that layer"));
    }
    let copy = p.get("copy").and_then(Value::as_bool).unwrap_or(false);
    let index = match p.get("effect") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_u64().and_then(|i| usize::try_from(i).ok()).ok_or_else(|| bad(CMD, "`effect` must be an effect index"))?),
    };
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let src = d.doc.layer(from).ok_or(EngineError::NoLayer(from))?;
    d.doc.layer(to).ok_or(EngineError::NoLayer(to))?;
    let payload = match index {
        Some(i) => {
            let e = src.effects.items.get(i).cloned().ok_or_else(|| bad(CMD, format!("the layer has no effect {i}")))?;
            Effects { enabled: true, items: vec![e], psd_raw: None, reference: None }
        }
        None => Effects { psd_raw: None, ..src.effects.clone() },
    };
    if payload.items.is_empty() {
        return Err(bad(CMD, "the layer has no layer effects"));
    }
    // The reference names of a whole fx drag; one effect's drag was not measured and keeps its name.
    let label = match (index.is_none(), copy) {
        (true, true) => "Duplicate all layer effects",
        (true, false) => "Move all layer effects",
        (false, true) => "Copy Layer Effects",
        (false, false) => "Move Layer Effects",
    };
    s.edit(label, |doc, _| {
        let dst = doc.layer_mut(to).ok_or(EngineError::NoLayer(to))?;
        dst.effects.psd_raw = None;
        // The legacy block kept beside the modern style no longer describes the layer, whatever moved.
        dst.psd_blocks.retain(|(key, _)| key != b"lrFX");
        if index.is_some() {
            dst.effects.enabled = true;
            for e in payload.items {
                // A new stroke or drop shadow stops at ten, as `layer.layerStyle.stroke` with `add` does (#15140).
                if let Some(why) = crate::layer_style::instance_limit(&dst.effects.items, &e) {
                    return Err(bad(CMD, why));
                }
                let same = if crate::layer_style::allows_several(&e) {
                    None
                } else {
                    dst.effects.items.iter().position(|x| std::mem::discriminant(x) == std::mem::discriminant(&e))
                };
                match same.and_then(|i| dst.effects.items.get_mut(i)) {
                    Some(slot) => *slot = e,
                    None => dst.effects.items.push(e),
                }
            }
        } else {
            dst.effects = payload;
        }
        // The received effects sit in Photoshop's canonical kind order, whatever order the source
        // list or the drag held (drop shadow last); same-kind instances keep their relative order.
        photocraft_doc::sort_effects_canonical(&mut dst.effects.items);
        if !copy {
            let src = doc.layer_mut(from).ok_or(EngineError::NoLayer(from))?;
            match index {
                Some(i) if i < src.effects.items.len() => {
                    src.effects.items.remove(i);
                    src.effects.psd_raw = None;
                    src.psd_blocks.retain(|(key, _)| key != b"lrFX");
                }
                Some(_) => {}
                None => {
                    src.effects = Effects::default();
                    // The legacy block kept beside the modern style would bring the moved style back on export.
                    src.psd_blocks.retain(|(key, _)| key != b"lrFX");
                }
            }
        }
        Ok(())
    })?;
    Ok(json!({"from": from.0, "to": to.0}))
}

/// Effects drawn beneath the layer (they become separate layers below it, unclipped).
fn is_below(e: &Effect) -> bool {
    match e {
        Effect::DropShadow(_) | Effect::OuterGlow(_) => true,
        Effect::Stroke(st) => st.position == photocraft_doc::StrokePosition::Outside,
        Effect::BevelEmboss(b) => {
            matches!(b.style, photocraft_doc::BevelStyle::OuterBevel | photocraft_doc::BevelStyle::Emboss | photocraft_doc::BevelStyle::PillowEmboss)
        }
        _ => false,
    }
}

fn effect_common_mut(e: &mut Effect) -> Option<&mut photocraft_doc::FxCommon> {
    match e {
        Effect::DropShadow(s) | Effect::InnerShadow(s) => Some(&mut s.common),
        Effect::OuterGlow(g) | Effect::InnerGlow(g) => Some(&mut g.common),
        Effect::Stroke(s) => Some(&mut s.common),
        Effect::ColorOverlay { common, .. } | Effect::GradientOverlay { common, .. } | Effect::PatternOverlay { common, .. } => Some(common),
        Effect::Satin(s) => Some(&mut s.common),
        Effect::BevelEmboss(_) => None,
    }
}

struct EffectLayerSpec {
    suffix: &'static str,
    effect: Effect,
    blend: BlendMode,
    opacity: f32,
    below: bool,
    inner_bevel: bool,
}

fn effect_layer_specs(e: &Effect) -> Vec<EffectLayerSpec> {
    if let Effect::BevelEmboss(b) = e
        && b.style == photocraft_doc::BevelStyle::InnerBevel
    {
        // Listed topmost-first to match `above`'s insertion at `at + 1`: Shadows ends up above
        // Highlights, matching `paint_bevel`'s highlight-then-shadow paint order.
        let mut shadows = b.clone();
        shadows.highlight.blend = BlendMode::Normal;
        shadows.highlight.opacity = 0.0;
        shadows.shadow.blend = BlendMode::Normal;
        shadows.shadow.opacity = 1.0;

        let mut highlights = b.clone();
        highlights.highlight.blend = BlendMode::Normal;
        highlights.highlight.opacity = 1.0;
        highlights.shadow.blend = BlendMode::Normal;
        highlights.shadow.opacity = 0.0;

        return vec![
            EffectLayerSpec {
                suffix: "Inner Bevel Shadows",
                effect: Effect::BevelEmboss(shadows),
                blend: b.shadow.blend,
                opacity: b.shadow.opacity,
                below: false,
                inner_bevel: true,
            },
            EffectLayerSpec {
                suffix: "Inner Bevel Highlights",
                effect: Effect::BevelEmboss(highlights),
                blend: b.highlight.blend,
                opacity: b.highlight.opacity,
                below: false,
                inner_bevel: true,
            },
        ];
    }
    let mut e1 = e.clone();
    let (blend, opacity) = match effect_common_mut(&mut e1) {
        Some(c) => {
            let r = (c.blend, c.opacity);
            c.blend = BlendMode::Normal;
            c.opacity = 1.0;
            r
        }
        None => (BlendMode::Normal, 1.0),
    };
    vec![EffectLayerSpec { suffix: e.label(), effect: e1, blend, opacity, below: is_below(e), inner_bevel: false }]
}

/// Layer › Layer Style › Create Layer: each enabled effect is rendered on its own (normal blend,
/// full opacity) into a pixel layer named like Photoshop's ("<layer>'s Drop Shadow"), carrying the
/// effect's blend mode and opacity. Shadows/glows/outer strokes go below the layer; inner effects
/// and overlays go above it, clipped to it. An Inner Bevel splits into two clipped layers above
/// the source: Shadows over Highlights, carrying each pass's blend mode and opacity. When the
/// source is the clipping base, each pass stores coverage within its shape so clipping supplies
/// the shape alpha. The source keeps its pixels and loses its effects.
fn create_layer(s: &mut Session, p: &Value) -> Result<Value> {
    let id = layer_param(s, p)?;
    let edit = move |doc: &mut Document, active: &mut Option<LayerId>, _: &crate::jobs::JobCtx| {
        let canvas = doc.bounds();
        let fmt = doc.pixel_format();
        let l = doc.layer(id).ok_or(EngineError::NoLayer(id))?.clone();
        let effects: Vec<Effect> = l.effects.items.iter().filter(|e| e.enabled()).cloned().collect();
        if effects.is_empty() || !l.effects.enabled {
            return Err(other("the layer has no layer effects"));
        }
        let area = l.surface().map_or(canvas, |s| s.content_bounds().union(&canvas)).inflate(256);
        // Each effect is rendered over the whole area (an RGBA f32 buffer) and turned into the
        // document's samples at once: refused before anything is rendered when that is past the
        // dense budget (#25484), as the other render callers are.
        let bytes_per_px = 16 + 4 * fmt.channels() as u64;
        crate::allocation::check_dense(area, bytes_per_px, "Layer Style › Create Layer")?;
        let light = doc.global_light;
        let mut below = Vec::new();
        let mut above = Vec::new();
        for e in effects {
            for spec in effect_layer_specs(&e) {
                // An already clipped source shares a different base with the new layers.
                let relative_coverage = spec.inner_bevel && !l.clipped;
                let mut alone = l.clone();
                alone.visible = true;
                alone.opacity = 1.0;
                alone.blend = BlendMode::Normal;
                alone.clipped = false;
                if !relative_coverage {
                    alone.mask = None;
                }
                // Fill opacity 0 hides the layer's own pixels; effects still draw.
                alone.fill_opacity = 0.0;
                alone.effects.items = vec![spec.effect];
                alone.effects.psd_raw = None;
                let mut tmp = Document::new("fx", doc.size, doc.mode, doc.depth);
                tmp.global_light = light;
                tmp.patterns = doc.patterns.clone();
                tmp.layers = vec![alone].into();
                tmp.mark_from_artboard(doc, [id]);
                let buf = if relative_coverage {
                    let dissolve_opacity = (spec.blend == BlendMode::Dissolve).then_some(spec.opacity);
                    photocraft_compose::render_inner_bevel_layer(&tmp, id, area, dissolve_opacity)
                } else {
                    photocraft_compose::render(&tmp, area)
                };
                let mut surf = Surface::new(fmt);
                let data: Vec<f32> = buf.px.iter().flat_map(|q| photocraft_raster::from_rgba(&fmt, *q)).collect();
                // The buffer's own rect: the renderer gives an empty one past its cap.
                if !buf.rect.is_empty() {
                    surf.write_region(buf.rect, &data);
                }
                surf.prune();
                let mut nl = Layer::new(format!("{}'s {}", l.name, spec.suffix), LayerContent::Raster(surf));
                nl.blend = spec.blend;
                nl.opacity = spec.opacity;
                if spec.below {
                    below.push(nl);
                } else {
                    nl.clipped = true;
                    above.push(nl);
                }
            }
        }
        let n = below.len() + above.len();
        // Insert in list order at a fixed slot, so each bucket stacks bottom-to-top in the
        // compositor's paint order: `effects.items` is topmost-first and every paint pass takes the
        // last-listed effect first, so the first-listed effect ends up on top. Clipped layers go
        // above the source, exterior ones below it.
        let path = doc.path_of(id).ok_or(EngineError::NoLayer(id))?;
        let (&at, parent) = path.split_last().ok_or_else(|| other("bad layer path"))?;
        let sib =
            if parent.is_empty() { &mut doc.layers } else { doc.layer_at_mut(parent).and_then(|t| t.children_mut()).ok_or_else(|| other("bad layer path"))? };
        let src = &mut sib[at];
        src.effects.items.clear();
        src.effects.psd_raw = None;
        for nl in above {
            sib.insert(at + 1, nl);
        }
        for nl in below {
            sib.insert(at, nl);
        }
        *active = Some(id);
        Ok(n)
    };
    crate::jobs::edit_job(s, "Create Layers", edit, |made| json!({"layers": made}))
}

/// Layer › Layer Content Options…: which editor the active layer opens (UIs show it).
fn content_options(s: &mut Session, _: &Value) -> Result<Value> {
    let l = active_layer(s).map_err(other)?;
    let editor = match &l.content {
        LayerContent::Adjustment(a) => {
            format!("adjustment:{}", crate::commands::adjustment_kind(a))
        }
        LayerContent::Fill(_) => "fill".into(),
        LayerContent::Text(_) => "text".into(),
        LayerContent::Smart(_) => "smartObject".into(),
        LayerContent::Shape(_) => "shape".into(),
        // The filter's dialog on the layer's parameters (`layer.setFilterLayer`).
        LayerContent::Filter(f) => format!("filter:{}", f.command),
        other => {
            return Err(EngineError::Other(format!("{} layers have no content options", other.kind_name())));
        }
    };
    Ok(json!({"layer": l.id.0, "editor": editor}))
}

// ---------- export just the active layer ----------

/// The layer rendered alone (visible, its blend mode ignored) and trimmed to its pixels, as a
/// one-layer document — what Export As does for a layer.
/// The error [`layer_document`] gives for a layer with nothing on the canvas: an empty pixel
/// layer, an adjustment layer, a layer entirely off the canvas.
const EMPTY_LAYER: &str = "the layer is empty";

/// Whether `e` is [`layer_document`]'s error for a layer with nothing on the canvas, which a
/// several-layer export skips (#14806), rather than a real failure.
pub fn is_empty_layer(e: &EngineError) -> bool {
    matches!(e, EngineError::Other(msg) if msg == EMPTY_LAYER)
}

/// Whether `l` draws nothing at all: no opacity, or, without effects, no fill opacity or a fill of a colour with none.
/// Fill opacity counts only where it fades everything the layer draws: a shape's vector stroke and a frame's stroke stay
/// at zero Fill, and a group's Fill doesn't fade its layers. Opacity does not fade an artboard's background.
fn draws_nothing(l: &Layer) -> bool {
    let no_effects = !l.effects.enabled || l.effects.items.is_empty();
    let fill_is_all = l.frame.is_none()
        && match &l.content {
            LayerContent::Raster(_) | LayerContent::Fill(_) | LayerContent::Smart(_) => true,
            LayerContent::Shape(s) => s.stroke.is_none(),
            _ => false,
        };
    // An artboard's background is painted at full strength whatever the group's opacity.
    let board_paints = l.artboard().is_some_and(|a| a.background.rgba().is_some());
    (l.opacity <= 0.0 && !board_paints)
        || (no_effects
            && ((fill_is_all && l.fill_opacity <= 0.0) || matches!(&l.content, LayerContent::Fill(photocraft_doc::Fill::Solid(c)) if c.alpha <= 0.0)))
}

/// Where `l` can draw within `canvas`: [`photocraft_compose::composite_bounds`], which counts a fill layer as the whole
/// canvas, cut down by what limits a fill there. A layer without effects whose enabled mask hides everywhere but its own
/// pixels draws only inside them, and a plain group draws only where its children do, of which a layer clipped to a base
/// below it draws only inside that base. Anything else keeps `composite_bounds`, a Frame (its stroke isn't masked) too.
fn export_bounds(l: &Layer, canvas: Rect) -> Option<Rect> {
    let mut b = photocraft_compose::composite_bounds(l, canvas)?;
    // A Frame's stroke is drawn over the masked content without the mask, so its bounds stay.
    let frame_stroke = l.frame.is_some() || matches!(&l.content, LayerContent::Group(g) if g.frame_stroke.is_some());
    if b.is_empty() || frame_stroke || photocraft_compose::effects::has_effects(l) {
        return Some(b);
    }
    if let Some(m) = l.mask.as_ref().filter(|m| m.enabled)
        && !photocraft_compose::masks::has_feather(l)
        && m.density >= 1.0
        && m.surface.default_pixel().first().is_some_and(|v| *v <= 0.0)
    {
        b = b.intersect(&photocraft_compose::bounds::content_bounds(&m.surface));
    }
    if let LayerContent::Group(g) = &l.content
        && g.artboard.is_none()
        && g.frame_stroke.is_none()
        && l.frame.is_none()
        && !photocraft_compose::advanced::shapeless(l)
    {
        let mut drawn = Rect::EMPTY;
        for (i, c) in g.children.iter().enumerate().filter(|(_, c)| c.visible) {
            // A layer clipped to a base is drawn inside it, unless the base is an adjustment (they are drawn atop its
            // result, everywhere).
            let base = if c.clipped { g.children[..i].iter().rev().find(|s| !s.clipped) } else { None };
            if base.is_some_and(|s| !matches!(s.content, LayerContent::Adjustment(_))) {
                continue;
            }
            let Some(cb) = export_bounds(c, canvas) else { return Some(b) };
            if !cb.is_empty() {
                drawn = if drawn.is_empty() { cb } else { drawn.union(&cb) };
            }
        }
        b = b.intersect(&drawn);
    }
    Some(b)
}

pub fn layer_document(doc: &Document, id: LayerId) -> Result<Document> {
    let l = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    // A layer drawn alone is the one the group whitening below reads; a clipping stack paints
    // other layers too, so it keeps its colours.
    let clip = clipping_stack(doc, id);
    let alone = clip.is_none().then(|| export_base(l));
    let layers = clip.unwrap_or_else(|| alone.iter().cloned().collect());
    let canvas = doc.bounds();
    // Only where the layer can draw (a clipping group: where its base draws). The whole canvas of a
    // storyboard over 2^30 px is more than one render holds: it came back empty, and the layer was
    // reported empty.
    // A Multichannel document's picture is its channels, printed as the backdrop under every layer
    // across the canvas (its Background row is left transparent): all of it is there.
    let area = if doc.mode == ColorMode::Multichannel { canvas } else { export_bounds(&layers[0], canvas).unwrap_or(canvas).intersect(&canvas) };
    // A layer that can't draw anything is empty whatever its bounds (a Solid Color fill with no opacity covers the
    // canvas): said so before the size check, so Export As of several layers skips it, as it did. In a clipping group
    // the clipped layers can still draw inside a base that doesn't (Blend Clipped Layers as Group off), so the group
    // is empty only when none of its layers draws.
    // A Multichannel document's channels are printed whatever its layers draw.
    if area.is_empty() || (doc.mode != ColorMode::Multichannel && layers.iter().all(draws_nothing)) {
        return Err(other(EMPTY_LAYER));
    }
    if u64::from(area.width()) * u64::from(area.height()) > photocraft_compose::MAX_RENDER_PIXELS {
        return Err(other(format!("the layer covers {} × {} px, more than one image can hold", area.width(), area.height())));
    }
    let mut tmp = doc.clone();
    tmp.layers = layers.into();
    let stack: Vec<_> = tmp.layers.iter().map(|l| l.id).collect();
    tmp.mark_from_artboard(doc, stack);
    tmp.selection = None;
    let mut buf = photocraft_compose::render(&tmp, area);
    let w = area.width() as usize;
    let mut b = Rect::EMPTY;
    for (i, q) in buf.px.iter().enumerate() {
        if q[3] > 0.0 {
            let (x, y) = (area.x0 + (i % w) as i32, area.y0 + (i / w) as i32);
            b = b.union(&Rect::new(x, y, x + 1, y + 1));
        }
    }
    if b.is_empty() {
        return Err(other(EMPTY_LAYER));
    }
    // #14990: the area a group's children never painted is empty, and the reference application
    // stores it as 255,255,255,0 - all of it, including the pixels right against a child's edge,
    // which no rule read from the flattened pixels can tell apart from a pixel an effect reached.
    // Inside a leaf's own pixels, grown by the margin its effects reach, the colour that was painted
    // stays: that is what keeps the fully clear outer corner of a 5 px outside stroke its black
    // (#14816). Only an RGB document at 8 bits was measured, so a grayscale or CMYK document and a
    // 16- or 32-bit depth keep the colours they have, as elsewhere in #14816.
    if let Some(alone) = alone.as_ref().filter(|a| a.is_group())
        && doc.mode == ColorMode::Rgb
        && doc.depth == SampleType::U8
    {
        never_painted_to_white(&mut buf.px, w, area, b, alone);
    }
    let fmt = doc.pixel_format();
    let mut out = Document::new(l.name.clone(), photocraft_doc::Size::new(b.width(), b.height()), doc.mode, doc.depth);
    out.resolution_dpi = doc.resolution_dpi;
    out.icc_profile = doc.icc_profile.clone();
    let mut surf = Surface::new(fmt);
    let rows: Vec<f32> = (b.y0..b.y1)
        .flat_map(|y| {
            let row = (y - area.y0) as usize * w;
            let px = &buf.px;
            (b.x0..b.x1).flat_map(move |x| photocraft_raster::from_rgba(&fmt, px[row + (x - area.x0) as usize]))
        })
        .collect();
    surf.write_region(Rect::from_xywh(0, 0, b.width(), b.height()), &rows);
    out.layers.push(Layer::new(l.name.clone(), LayerContent::Raster(surf)));
    Ok(out)
}

/// The boxes the group's descendants paint, each grown by the margin its own effects reach: inside
/// one of them a transparent pixel is a hole in the layer or an effect's edge, and keeps the colour
/// written there. A container's own bounds are its visible children's union, a rectangle that also
/// covers the empty corners nothing painted, so a group joins the reach only where it paints
/// something of its own: an enabled layer style, a Frame's stroke, an Artboard's board. Pixels of the
/// exported bounds outside every box were never painted by anything, and are stored white with a zero
/// alpha (#14990, #14816 review). The exported group itself follows the same rule (#14968 review):
/// a root without paint of its own adds nothing, and one with a style grows the reach like any
/// other group. The boxes are rasterised into one bit per exported pixel before the pixels are
/// visited (#14968 review), so a clear pixel costs one bit read instead of a scan of every box: a
/// 4096 × 4096 group with 1000 children would otherwise ask whether ~16 million clear pixels lie in
/// each box.
fn never_painted_to_white(px: &mut [[f32; 4]], w: usize, area: Rect, b: Rect, group: &Layer) {
    let mut reach: Vec<Rect> = Vec::new();
    let mut stack: Vec<&Layer> = vec![group];
    while let Some(l) = stack.pop() {
        let mut paints = true;
        if let Some(kids) = l.children() {
            stack.extend(kids.iter().filter(|k| k.visible));
            paints = photocraft_compose::effects::has_effects(l) || l.frame.is_some() || l.artboard().is_some();
        }
        if !paints {
            continue;
        }
        let own = photocraft_compose::layer_bounds(l, area);
        if own.is_empty() {
            continue;
        }
        let margin = if photocraft_compose::effects::has_effects(l) { photocraft_compose::effects::margin(l) } else { 0 };
        reach.push(own.inflate(margin));
    }
    // One bit per pixel of the exported bounds `b`, set where any reach box covers it. `b` is a
    // subset of `area`, whose pixels `px` already holds, so `bw * bh` stays within that buffer.
    let (bw, bh) = (b.width() as usize, b.height() as usize);
    let mut covered = vec![0u8; bw.saturating_mul(bh) / 8 + 1];
    for r in &reach {
        let r = r.intersect(&b);
        if r.is_empty() {
            continue;
        }
        let (x0, y0) = ((r.x0 - b.x0) as usize, (r.y0 - b.y0) as usize);
        let (x1, y1) = ((r.x1 - b.x0) as usize, (r.y1 - b.y0) as usize);
        for y in y0..y1 {
            let row = y * bw;
            for x in x0..x1 {
                let i = row + x;
                covered[i / 8] |= 1u8 << (i % 8);
            }
        }
    }
    for y in 0..bh {
        let row = y * bw;
        for x in 0..bw {
            let i = row + x;
            if covered[i / 8] & (1u8 << (i % 8)) != 0 {
                continue;
            }
            let (x, y) = (b.x0 + x as i32, b.y0 + y as i32);
            let Some(q) = px.get_mut((y - area.y0) as usize * w + (x - area.x0) as usize) else { continue };
            if q[3] > 0.0 {
                continue;
            }
            *q = [1.0, 1.0, 1.0, 0.0];
        }
    }
}

/// `l` as an export draws it at the bottom of its stack: shown, unclipped, in Normal (Pass
/// Through for a group), whatever its own visibility and blend mode.
fn export_base(l: &Layer) -> Layer {
    let mut base = l.clone();
    base.visible = true;
    base.blend = if base.is_group() { BlendMode::PassThrough } else { BlendMode::Normal };
    base.clipped = false;
    base
}

/// The layers an export of `id` draws when it is part of a clipping group: the base (as
/// [`export_base`]) and every layer clipped to it, keeping their own settings, whichever of them
/// `id` is (#14813). `None` when `id` has no clipping group, so it is drawn alone.
fn clipping_stack(doc: &Document, id: LayerId) -> Option<Vec<Layer>> {
    let path = doc.path_of(id)?;
    let (&i, parent) = path.split_last()?;
    let siblings = if parent.is_empty() { &doc.layers[..] } else { doc.layer_at(parent)?.children()? };
    // Layers are bottom to top: a clipped layer clips to the nearest unclipped one below it.
    let base = (0..=i).rev().find(|&b| !siblings[b].clipped)?;
    let end = (base + 1..siblings.len()).find(|&j| !siblings[j].clipped).unwrap_or(siblings.len());
    if end == base + 1 {
        return None;
    }
    let mut stack = siblings[base..end].to_vec();
    stack[0] = export_base(&stack[0]);
    // The exported layer itself is shown whatever its own visibility, as a layer exported alone is.
    stack.iter_mut().filter(|l| l.id == id).for_each(|l| l.visible = true);
    Some(stack)
}

fn export_layer(s: &mut Session, p: &Value, cmd: &str, png_only: bool) -> Result<Value> {
    let id = layer_param(s, p)?;
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let mut ldoc = layer_document(&d.doc, id)?;
    let path = p.get("path").and_then(Value::as_str).filter(|s| !s.is_empty()).ok_or_else(|| bad(cmd, "missing `path` (UIs ask for one)"))?;
    let lower = path.to_ascii_lowercase();
    if png_only && !lower.ends_with(".png") {
        return Err(bad(cmd, "Quick Export as PNG writes .png files"));
    }
    let scale = num(p, "scale", 100.0).clamp(1.0, 1000.0);
    // Export As › Resample; checked even at 100 % so a typo never goes unnoticed.
    let resample = match p.get("resample") {
        None | Some(Value::Null) => crate::export_preset_cmds::DEFAULT_RESAMPLE,
        Some(v) => crate::export_preset_cmds::export_resample(v.as_str().ok_or_else(|| bad(cmd, "`resample` must be a string"))?).map_err(|e| bad(cmd, e))?,
    };
    if (scale - 100.0).abs() > 1e-3 {
        let mut tmp = Session::new();
        tmp.add_document(ldoc, None);
        let w = (tmp.active().map_or(1, |d| d.doc.size.width) as f32 * scale / 100.0).round().max(1.0);
        tmp.execute("image.imageSize", json!({"width": w, "resample": resample}))?;
        ldoc = (*tmp.active().ok_or(EngineError::NoDocument)?.doc).clone();
    }
    // A layer's PNG always keeps its alpha channel, opaque layer or not, and stores the pixels
    // nothing painted inside its bounds as white (#14816). Only PNG was measured, so other
    // formats keep today's layout (#14968 review); File > Export As of the whole document goes on
    // dropping an opaque composite's alpha.
    let opts = photocraft_io::ExportOptions { layer_alpha: lower.ends_with(".png"), ..Default::default() };
    let out = photocraft_io::export(&ldoc, path, &opts).map_err(|e| other(e.to_string()))?;
    write_file(path, &out.bytes)?;
    Ok(json!({"path": path, "bytes": out.bytes.len(), "width": ldoc.size.width, "height": ldoc.size.height, "warnings": out.warnings}))
}

#[cfg(not(target_arch = "wasm32"))]
fn write_file(path: &str, bytes: &[u8]) -> Result<()> {
    crate::file_cmds::write_file(path, bytes)
}

#[cfg(target_arch = "wasm32")]
fn write_file(_: &str, _: &[u8]) -> Result<()> {
    Err(other("writing files needs the desktop app"))
}

macro_rules! spec {
    ($id:literal, $label:literal, [$($m:literal),*], $params:literal, $en:expr, $run:expr) => {
        CommandSpec { id: $id, label: $label, menu: &[$($m),*], shortcut: None, params: $params, enabled: $en, run: $run, journal: true }
    };
}

/// `layer.exportAs`' params: its `resample` offers the methods of [`crate::export_preset_cmds::RESAMPLE`], in its order.
fn export_as_params() -> &'static str {
    let methods: Vec<&str> = crate::export_preset_cmds::RESAMPLE.iter().map(|(key, _)| *key).collect();
    crate::vector_cmds::leak(format!(
        r##"{{"layer":id?,"path":text,"scale":1..1000=100,"resample":"{}"="{}"}} (format from the path's extension; the document is not resampled)"##,
        methods.join("|"),
        crate::export_preset_cmds::DEFAULT_RESAMPLE
    ))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!("layer.layerMask.apply", "Apply", ["Layer", "Layer Mask"], r##"{"layer":id?}"##, has_raster_with_mask, apply_mask),
        spec!(
            "layer.layerMask.fromTransparency",
            "From Transparency",
            ["Layer", "Layer Mask"],
            r##"{"layer":id?}"##,
            can_mask_from_transparency,
            mask_from_transparency
        ),
        spec!(
            "layer.layerMask.hideSelection",
            "Hide Selection",
            ["Layer", "Layer Mask"],
            r##"{"layer":id?} (no layer: every selected layer that can take a mask)"##,
            has_selection_layer,
            hide_selection
        ),
        spec!("layer.maskAllObjects", "Mask All Objects", ["Layer"], r##"{"layer":id?}"##, can_mask_all_objects, mask_all_objects),
        spec!("layer.matting.defringe", "Defringe…", ["Layer", "Matting"], r##"{"width":1..200=1}"##, can_matte, matting_defringe),
        spec!("layer.matting.removeBlackMatte", "Remove Black Matte", ["Layer", "Matting"], "{}", can_remove_matte, |s, _| remove_matte(s, false)),
        spec!("layer.matting.removeWhiteMatte", "Remove White Matte", ["Layer", "Matting"], "{}", can_remove_matte, |s, _| remove_matte(s, true)),
        spec!(
            "layer.matting.colorDecontaminate",
            "Color Decontaminate…",
            ["Layer", "Matting"],
            r##"{"amount":0..100=100,"radius":1..100=4}"##,
            has_raster_with_enabled_mask,
            color_decontaminate
        ),
        stack_spec!("entropy", "Entropy", Some(StackMode::Entropy)),
        stack_spec!("kurtosis", "Kurtosis", Some(StackMode::Kurtosis)),
        stack_spec!("maximum", "Maximum", Some(StackMode::Maximum)),
        stack_spec!("mean", "Mean", Some(StackMode::Mean)),
        stack_spec!("median", "Median", Some(StackMode::Median)),
        stack_spec!("minimum", "Minimum", Some(StackMode::Minimum)),
        stack_spec!("range", "Range", Some(StackMode::Range)),
        stack_spec!("skewness", "Skewness", Some(StackMode::Skewness)),
        stack_spec!("standardDeviation", "Standard Deviation", Some(StackMode::StandardDeviation)),
        stack_spec!("summation", "Summation", Some(StackMode::Summation)),
        stack_spec!("variance", "Variance", Some(StackMode::Variance)),
        stack_spec!("none", "None", None),
        spec!(
            "layer.smartObjects.revealInFinder",
            "Reveal in Finder",
            ["Layer", "Smart Objects"],
            r##"{"dryRun":bool=false}"##,
            |s| crate::smart_cmds::unmixed(s).and_then(|_| native(s)).and_then(|_| has_linked_smart(s)),
            reveal_in_finder
        ),
        spec!(
            "layer.layerStyle.blendingOptions",
            "Blending Options…",
            ["Layer", "Layer Style"],
            r##"{"layer":id?,"blend":"normal|multiply|…"?,"opacity":0..100?,"fillOpacity":0..100?,"blendIf":{"channel":"gray|red|green|blue|cyan|…"|index="gray","thisLayer":[black,white]|[blackLo,blackHi,whiteLo,whiteHi]?,"underlying":[…]?}|[{…},…]|null?,"channels":[bool,…]?,"knockout":"none|shallow|deep"?,"blendInteriorEffectsAsGroup":bool?,"blendClippedLayersAsGroup":bool?,"transparencyShapesLayer":bool?,"layerMaskHidesEffects":bool?,"vectorMaskHidesEffects":bool?} (Blend If values 0..255; split points fade; null resets. Advanced Blending: channels = which colour channels blend (R G B / C M Y K / L a b); PhotoCraft's defaults are knockout none, interior effects off, clipped layers as group on, transparency shapes on, masks hide effects off)"##,
            super::enabled::layer_style_allowed,
            blending_options
        ),
        spec!(
            "layer.layerStyle.globalLight",
            "Global Light…",
            ["Layer", "Layer Style"],
            r##"{"angle":-360..360=120,"altitude":0..90=30}"##,
            global_light_enabled,
            global_light
        ),
        spec!("layer.layerStyle.createLayer", "Create Layer", ["Layer", "Layer Style"], r##"{"layer":id?}"##, has_effects, create_layer),
        spec!(
            "layer.layerStyle.scaleEffects",
            "Scale Effects…",
            ["Layer", "Layer Style"],
            r##"{"scale":1..1000=100,"layer":id?} (%: params (scripts, JSON) may pass more, 5000 scales by 50; sizes and distances are rounded half up to whole pixels within their ranges)"##,
            scale_effects_enabled,
            scale_effects
        ),
        spec!(
            "layer.layerStyle.transferEffects",
            "Move Layer Effects",
            [],
            r##"{"from":id,"to":id,"effect":index? (default: all effects),"copy":bool=false}"##,
            has_doc,
            transfer_effects
        ),
        CommandSpec {
            id: blend_into_scene::ID,
            label: "AI Blend into Scene",
            menu: &["Layer"],
            shortcut: None,
            params: "{} (blends the active layer into the layers below it through the shared AI layer's image.harmonize capability; fails, leaving the document unchanged, while no AI service is set up for it)",
            enabled: blend_into_scene::enabled,
            run: blend_into_scene::run,
            journal: true,
        },
        CommandSpec {
            id: "layer.layerContentOptions",
            label: "Layer Content Options…",
            menu: &["Layer"],
            shortcut: None,
            params: "{}",
            enabled: has_content_options,
            run: content_options,
            journal: false,
        },
        spec!("layer.quickExportAsPng", "Quick Export as PNG", ["Layer"], r##"{"layer":id?,"path":text}"##, has_layer, |s, p| export_layer(
            s,
            p,
            "layer.quickExportAsPng",
            true
        )),
        CommandSpec {
            id: "layer.exportAs",
            label: "Export As…",
            menu: &["Layer"],
            shortcut: None,
            params: export_as_params(),
            enabled: has_layer,
            run: |s, p| export_layer(s, p, "layer.exportAs", false),
            journal: true,
        },
    ]
}

pub mod blend_into_scene;

#[cfg(test)]
#[path = "color_decontaminate_enabled_tests.rs"]
mod color_decontaminate_enabled_tests;
#[cfg(test)]
#[path = "color_decontaminate_mask_tests.rs"]
mod color_decontaminate_mask_tests;
#[cfg(test)]
#[path = "layer_mask_from_transparency_history_tests.rs"]
mod layer_mask_from_transparency_history_tests;
#[cfg(test)]
#[path = "layer_mask_from_transparency_pixels_tests.rs"]
mod layer_mask_from_transparency_pixels_tests;

#[cfg(test)]
#[path = "layer_menu_cmds/export_clipping_tests.rs"]
mod export_clipping_tests;
#[cfg(test)]
mod global_light_background_only_tests;
#[cfg(test)]
mod global_light_new_document_default_tests;
#[cfg(test)]
#[path = "layer_mask_apply_disabled_tests.rs"]
mod layer_mask_apply_disabled_tests;
#[cfg(test)]
#[path = "layer_mask_apply_pixel_lock_tests.rs"]
mod layer_mask_apply_pixel_lock_tests;
#[cfg(test)]
#[path = "scale_effects_multi_select_tests.rs"]
mod scale_effects_multi_select_tests;
#[cfg(test)]
#[path = "scale_effects_noop_tests.rs"]
mod scale_effects_noop_tests;
#[cfg(test)]
mod stack_mode_history_tests;
#[cfg(test)]
mod stack_mode_selection_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "scale_effects_rounding_tests.rs"]
mod scale_effects_rounding_tests;

#[cfg(test)]
#[path = "matting_background_tests.rs"]
mod matting_background_tests;

#[cfg(test)]
#[path = "remove_matte_selected_layers_tests.rs"]
mod remove_matte_selected_layers_tests;

#[cfg(test)]
#[path = "layer_mask_from_transparency_locks_tests.rs"]
mod layer_mask_from_transparency_locks_tests;

#[cfg(test)]
#[path = "remove_matte_cmyk_tests.rs"]
mod remove_matte_cmyk_tests;
