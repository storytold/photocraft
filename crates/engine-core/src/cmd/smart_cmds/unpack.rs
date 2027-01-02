//! Layer › Smart Objects › Convert to Layers: unpacks a smart object's contents back into layers
//! at its placement, as Photoshop does. Several layers land in a group named "<name> - Smart Object
//! Group", which carries its opacity, blend mode, masks and style; a single layer replaces the
//! smart object directly when those fold into it without changing the look. Smart filters are
//! discarded (the result reports how many) unless `retainFilters` asks to keep them, as the
//! reference application's Yes does (#18469): then the one unpacked layer takes the filtered
//! pixels, as Rasterize makes them, so the composite stays the same. Contents of several layers
//! drop the filters even then, as the reference does.
//!
//! On a scaled, rotated, skewed or distorted smart object the desktop app first asks whether to
//! retain the transforms (#18468); `retainTransforms: false` unpacks the contents at their own
//! size, unrotated, centred where the object sits. Without the parameter the transform is kept.

use crate::color_cmds::ColorExt;
use std::sync::Arc;

use craft_cms::Intent;
use photocraft_color::BlendMode;
use photocraft_doc::{Document, Group, Knockout, Layer, LayerContent, LayerId, Metadata, Pattern, SmartObject, SmartSource};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use super::{
    authorize_source, authorized_source_bytes, bad, decode_source, decode_source_with_warnings, detach_psd, lock_all, other, placement, shift_layer, smart,
};
use crate::commands::layer_param;
use crate::{EngineError, Result, Session};

/// The smart object's contents as they were saved, before any colour or depth conversion, with
/// the warnings of opening them.
fn source(s: &Session, doc: &Document, sm: &SmartObject) -> Result<(Document, Vec<String>)> {
    let (name, bytes) = authorized_source_bytes(s, "layer.smartObjects.convertToLayers", &doc.metadata, &sm.source)?
        .ok_or_else(|| other("the smart object's contents are unavailable (missing linked file?)"))?;
    decode_source_with_warnings(&name, &bytes)
}

/// The decoded contents `src` as layers in `doc`'s colour model, profile and depth, still in
/// source pixel coordinates, with the contents' patterns that `doc` lacks (pattern fills and
/// effects reference them by id), and the contents' canvas. A Background becomes a normal layer
/// (it can't sit above others).
fn contents(s: &Session, doc: &Document, mut src: Document, intent: Intent, bpc: bool) -> Result<(Vec<Layer>, Vec<Pattern>, Rect)> {
    let mode = doc.pixel_format().mode;
    if src.pixel_format().mode != mode || src.icc_profile != doc.icc_profile {
        // An untagged document is taken in its working space (#14224): the contents are re-encoded
        // into that space so they keep their look once they are layers on this canvas.
        s.color().await_untagged(doc);
        let destination = s.color().document_profile(doc);
        crate::color_cmds::convert_document(&mut src, &destination, intent, bpc)?;
        if src.pixel_format().mode != mode {
            return Err(other(format!("can't convert the smart object's contents to the document's {:?} mode", doc.mode)));
        }
    }
    if src.depth != doc.depth {
        crate::image_cmds::convert_layers_depth(&mut src.layers, doc.depth);
    }
    // Type sizes are points at the contents' resolution: rewrite them for the document's, keeping
    // their pixels, as a copy between documents does, so the type keeps its size when laid out again.
    crate::canvas_geom::retarget_type_resolution(&mut src, doc.resolution_dpi);
    let background_id = src.background().map(|l| l.id);
    let mut layers = std::mem::take(&mut *src.layers);
    for l in &mut layers {
        if Some(l.id) == background_id {
            l.name = "Layer 0".into();
            l.locks = Default::default();
        }
        embed_nested(doc, &src.metadata, l);
    }
    let patterns = std::mem::take(&mut src.patterns).into_iter().filter(|p| !doc.patterns.iter().any(|d| d.id == p.id)).collect();
    Ok((layers, patterns, src.bounds()))
}

/// Nested PSD placed layers find their files in the contents' own global blocks, which stay
/// behind: embed those sources so the nested smart objects keep rendering in the document,
/// restating any stored-size placement in source pixels before its PSD record is dropped (#10553).
fn embed_nested(doc: &Document, meta: &Metadata, l: &mut Layer) {
    let found = match &l.content {
        LayerContent::Smart(SmartObject { source: SmartSource::Linked { path }, .. }) => photocraft_io::linked::find_linked_file(meta, path),
        _ => None,
    };
    if let Some(f) = found {
        if let LayerContent::Smart(sm) = &mut l.content {
            let bytes = Arc::new(f.bytes);
            if let Some((m, pixels)) = super::contents::units_fit(sm, || super::rendering::read_contents_box(doc, sm, &f.file_name, &bytes)) {
                super::contents::restate_units(sm, &m, pixels);
            }
            sm.source = SmartSource::Embedded { file_name: f.file_name, bytes };
            sm.source_size = None;
        }
        detach_psd(l);
    }
    for c in l.children_mut().into_iter().flatten() {
        embed_nested(doc, meta, c);
    }
}

/// `sm`'s placement restated against the pixel `canvas` of its decoded contents (#10553).
fn restated_for<'a>(sm: &'a SmartObject, canvas: Rect) -> std::borrow::Cow<'a, SmartObject> {
    let pixels = [f64::from(canvas.x0), f64::from(canvas.y0), f64::from(canvas.x1), f64::from(canvas.y1)];
    match super::contents::psd_units_fit_for(sm, pixels) {
        Some((m, pixels)) => {
            let mut sm = sm.clone();
            super::contents::restate_units(&mut sm, &m, pixels);
            std::borrow::Cow::Owned(sm)
        }
        None => std::borrow::Cow::Borrowed(sm),
    }
}

fn warped(sm: &SmartObject) -> bool {
    sm.warp.as_ref().is_some_and(|w| !w.is_identity())
}

/// Whether the placement does more than move the contents: scaled, rotated, skewed, Distort or
/// Perspective.
fn transformed(sm: &SmartObject) -> bool {
    let [a, b, c, d, ..] = sm.transform.m;
    sm.perspective.is_some() || [a - 1.0, b, c, d - 1.0].iter().any(|v| v.abs() >= 1e-9)
}

/// Whether Convert to Layers on `layer` asks to retain the transforms: a smart object that is
/// scaled, rotated, skewed or distorted. One that is only moved converts without asking; a warped
/// one, or one whose contents can't be read (a missing linked file), is refused before any question.
pub fn asks_to_retain_transforms(doc: &Document, layer: &Layer) -> bool {
    let LayerContent::Smart(sm) = &layer.content else { return false };
    if warped(sm) {
        return false;
    }
    let Some((name, bytes)) = super::source_bytes(&doc.metadata, &sm.source) else { return false };
    if super::contents::placed_frame(sm).is_some() {
        // Restate against the same decoded canvas `place` uses, not a fractional preview frame.
        let Ok(src) = decode_source(&name, &bytes) else { return false };
        transformed(&restated_for(sm, src.bounds()))
    } else {
        transformed(sm)
    }
}

/// Moves unpacked layers from source pixels to where the smart object placed them: an exact
/// shift for whole-pixel moves, else its transform (type, shapes and nested smart objects stay
/// live; Distort and Perspective need them rasterized, as Free Transform does). Pixels repeat the
/// contents' `canvas` edge when shrunk, as the smart object's own render does (#16932). Without
/// `retain`, a transformed object's contents keep their own size and only move, by whole pixels, so
/// the centre of their `canvas` lands on the average of the placement's four corners, as Reset
/// Transform centres it.
fn place(s: &Session, doc: &Document, sm: &SmartObject, layers: &mut [Layer], canvas: Rect, retain: bool) -> Result<()> {
    if warped(sm) {
        return Err(other("a warped smart object can't be converted to layers; rasterize it instead (Layer › Smart Objects › Rasterize)"));
    }
    // Use the canvas of the contents just loaded, not a fresh read of the source: a linked file
    // replaced or removed meanwhile can't rescale or centre these layers by another file's size.
    let sm = restated_for(sm, canvas);
    let sm = sm.as_ref();
    if !retain && transformed(sm) {
        let [x0, y0, x1, y1] = [f64::from(canvas.x0), f64::from(canvas.y0), f64::from(canvas.x1), f64::from(canvas.y1)];
        let h = placement(sm);
        let (mut sx, mut sy) = (0.0, 0.0);
        for (u, v) in [(x0, y0), (x1, y0), (x1, y1), (x0, y1)] {
            let (px, py) = h.apply(u, v);
            sx += px;
            sy += py;
        }
        let (dx, dy) = ((sx / 4.0 - (x0 + x1) / 2.0).round(), (sy / 4.0 - (y0 + y1) / 2.0).round());
        if !dx.is_finite() || !dy.is_finite() {
            return Err(other("the smart object's placement is not a usable transform"));
        }
        // Saturating casts: a placement that far out moves the layers off any canvas either way.
        layers.iter_mut().for_each(|l| shift_layer(l, dx as i32, dy as i32));
        return Ok(());
    }
    let [a, b, c, d, e, f] = sm.transform.m;
    let whole = |v: f64| (v - v.round()).abs() < 1e-9;
    if sm.perspective.is_none() && [a - 1.0, b, c, d - 1.0].iter().all(|v| v.abs() < 1e-9) && whole(e) && whole(f) {
        // Saturating casts: a placement that far out moves the layers off any canvas either way.
        layers.iter_mut().for_each(|l| shift_layer(l, e.round() as i32, f.round() as i32));
        return Ok(());
    }
    // Unlike a whole-pixel shift, this path re-renders nested smart objects from their sources.
    // Check every read before transforming anything; missing nested sources keep their fallback pixels.
    if s.authorize.is_some() {
        let mut pending: Vec<&Layer> = layers.iter().collect();
        while let Some(l) = pending.pop() {
            if let LayerContent::Smart(sm) = &l.content {
                authorize_source(s, "layer.smartObjects.convertToLayers", doc, &sm.source)?;
            }
            pending.extend(l.children().into_iter().flatten());
        }
    }
    let h = placement(sm);
    let affine = sm.perspective.is_none().then_some(sm.transform);
    if let SmartSource::Embedded { bytes, .. } = &sm.source
        && photocraft_io::svg::is_svg(bytes)
        && let Some(transform) = affine
    {
        check_destination_shapes(layers, transform, doc.size, doc.pixel_format().bytes_per_pixel()).map_err(other)?;
    }
    // The method the object is drawn with: the layers keep its pixels, as in the reference application (#28339).
    let interp = photocraft_algo::warp::placement_interp(sm.sampling(), doc.pixel_format());
    for l in layers {
        released(l, |l| crate::transform_cmds::transform_layer_in_canvas(l, &h, affine, interp, canvas))?;
        crate::transform_cmds::refresh_transformed_content(doc, l, !h.is_identity())?;
    }
    Ok(())
}

/// Runs `f` with every lock and mask link in `l`'s tree released, so a transform moves all of
/// it (the contents move as one, whatever their locks), then restores them.
fn released(l: &mut Layer, f: impl FnOnce(&mut Layer) -> Result<()>) -> Result<()> {
    let mut saved = Vec::new();
    crate::image_cmds::for_each_layer(std::slice::from_mut(l), &mut |x| {
        saved.push((x.locks, x.mask.as_ref().map(|m| m.linked), x.vector_mask.as_ref().map(|m| m.linked)));
        x.locks = Default::default();
        x.mask.iter_mut().for_each(|m| m.linked = true);
        x.vector_mask.iter_mut().for_each(|m| m.linked = true);
    });
    let r = f(l);
    // A transform keeps the tree's shape, so the walk meets the layers in the same order.
    let mut saved = saved.into_iter();
    crate::image_cmds::for_each_layer(std::slice::from_mut(l), &mut |x| {
        let Some((locks, mask, vector)) = saved.next() else { return };
        x.locks = locks;
        if let (Some(m), Some(linked)) = (x.mask.as_mut(), mask) {
            m.linked = linked;
        }
        if let (Some(m), Some(linked)) = (x.vector_mask.as_mut(), vector) {
            m.linked = linked;
        }
    });
    r
}

/// Whether the smart layer's own properties fold into its one unpacked layer `c` without
/// changing the look: `c` blends normally and doesn't look at what's beneath it (alone in the
/// smart object, it lands on transparency; a knockout there stops at the smart object's bottom
/// instead of punching through to the Background, #9753), and nothing on the smart layer acts on
/// `c`'s composite in a way `c` can't carry (Blend If, channel exclusions). The smart layer's
/// masks, style and fill opacity move onto `c` when `c` is a pixel layer with none of its own
/// (#18467, measured in the reference application); other contents keep their group.
fn foldable(so: &Layer, c: &Layer) -> bool {
    let carries = so.mask.is_some() || so.vector_mask.is_some() || has_style(so) || so.fill_opacity < 1.0;
    so.blend_if.is_default()
        && so.excluded_channels == 0
        && !c.clipped
        // Normal/PassThrough fold under the smart layer's blend; matching blend (#18463 keeps the
        // source blend on the contents) folds the same way since assigning `so.blend` is a no-op.
        && (matches!(c.blend, BlendMode::Normal | BlendMode::PassThrough) || folds_matching_blend(so, c))
        && c.blend_if.is_default()
        && c.excluded_channels == 0
        && c.advanced.knockout == Knockout::None
        && (!carries || takes_smart_properties(so, c))
}

fn has_style(l: &Layer) -> bool {
    l.effects.enabled && !l.effects.items.is_empty()
}

/// `c` can hold the smart layer's masks, style and fill opacity with the same look: a pixel layer
/// without masks or a style of its own. A style reads the smart object's composite, so `c` must
/// then be at full opacity and fill, as that composite is `c` itself.
fn takes_smart_properties(so: &Layer, c: &Layer) -> bool {
    matches!(c.content, LayerContent::Raster(_))
        && c.mask.is_none()
        && c.vector_mask.is_none()
        && c.effects.items.is_empty()
        && (!has_style(so) || (c.opacity >= 1.0 && c.fill_opacity >= 1.0))
}

/// A contents layer `c` whose blend matches smart layer `so`'s folds only where one blend of the
/// two is the same as both: not with effects (inside the smart object they land on transparency,
/// folded they would blend with the layers beneath under their own modes), not below 100 % fill
/// (a special fill blend then mixes inside the contents only), not with either layer's advanced
/// blending (the folded layer keeps `c`'s, so `so`'s knockout or clipped-layer blending would be
/// lost), and not for Dissolve, whose two coverage tests are not one at the product opacity.
fn folds_matching_blend(so: &Layer, c: &Layer) -> bool {
    c.blend == so.blend
        && c.blend != BlendMode::Dissolve
        && (!c.effects.enabled || c.effects.items.is_empty())
        && c.fill_opacity >= 1.0
        && c.advanced.is_default()
        && so.advanced.is_default()
}

/// What replaces smart layer `so`: its one unpacked layer with `so`'s properties folded in, or a
/// group named "<name> - Smart Object Group" that carries them (isolated like the smart object,
/// never pass-through), as the reference application names it (#18467).
fn unpacked(so: &Layer, mut layers: Vec<Layer>) -> Layer {
    let blend = if so.blend == BlendMode::PassThrough { BlendMode::Normal } else { so.blend };
    if let [c] = layers.as_slice()
        && foldable(so, c)
        && let Some(mut l) = layers.pop()
    {
        l.name = so.name.clone();
        l.visible &= so.visible;
        l.opacity *= so.opacity;
        l.fill_opacity *= so.fill_opacity;
        l.blend = blend;
        l.clipped = so.clipped;
        l.locks = so.locks;
        l.label = so.label;
        l.link_group = so.link_group;
        if so.mask.is_some() {
            l.mask = so.mask.clone();
        }
        if so.vector_mask.is_some() {
            l.vector_mask = so.vector_mask.clone();
        }
        if !so.effects.items.is_empty() && l.effects.items.is_empty() {
            l.effects = so.effects.clone();
        }
        return l;
    }
    let mut g = so.clone();
    g.id = LayerId::fresh();
    g.psd_id = None;
    g.name = format!("{} - Smart Object Group", so.name);
    g.blend = blend;
    g.content = LayerContent::Group(Group { children: layers, expanded: true, artboard: None, frame_stroke: None });
    detach_psd(&mut g);
    g
}

/// Gives the links among `layers` (one smart object's contents) groups no layer in `used` has, keeping the layers
/// of one group together, and adds them to `used`. The contents number their groups as their own document did, so
/// kept as they are they would join the document's links, or another copy's.
fn remap_link_groups(layers: &mut [Layer], used: &mut std::collections::HashSet<u64>) -> Result<()> {
    let mut remapped = std::collections::HashMap::<u64, u64>::new();
    let mut exhausted = false;
    crate::image_cmds::for_each_layer(layers, &mut |l| {
        let Some(group) = l.link_group else { return };
        let next = remapped.get(&group).copied().or_else(|| {
            let free = (1..=u64::MAX).find(|g| !used.contains(g))?;
            used.insert(free);
            remapped.insert(group, free);
            Some(free)
        });
        exhausted |= next.is_none();
        l.link_group = next;
    });
    if exhausted { Err(other("no free linked-layer group id")) } else { Ok(()) }
}

/// Smart layer `so` as one pixel layer with its smart filters baked in: its rendered (filtered)
/// pixels in place of the smart object, its own properties kept, as Rasterize makes it. `None`
/// when a filter this build can't run leaves no rendered pixels to bake.
fn baked(doc: &Document, so: &Layer) -> Result<Option<Layer>> {
    let mut l = so.clone();
    if matches!(&l.content, LayerContent::Smart(sm) if sm.cache.is_none()) {
        super::refresh_layer(doc, &mut l)?;
    }
    let LayerContent::Smart(sm) = &mut l.content else { return Err(other("the layer is not a smart object")) };
    let Some(surface) = sm.cache.take() else { return Ok(None) };
    let fmt = doc.pixel_format();
    l.content = LayerContent::Raster(if surface.format() == fmt { surface } else { surface.convert(fmt) });
    l.id = LayerId::fresh();
    l.psd_id = None;
    detach_psd(&mut l);
    Ok(Some(l))
}

/// How many of `sm`'s smart filters the render cache does not apply (hidden ones, or all of
/// them when the smart filters are switched off), so baking drops them.
fn unrendered_filters(sm: &SmartObject) -> usize {
    sm.smart_filters.iter().filter(|f| !(sm.filters_enabled && f.visible)).count()
}

/// `retainFilters`: absent or null is false; anything but a boolean is refused.
fn retain_filters(p: &Value) -> Result<bool> {
    match p.get("retainFilters") {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(bad("layer.smartObjects.convertToLayers", "`retainFilters` must be true or false")),
    }
}

/// The smart objects Convert to Layers unpacks: `layer`, else every selected smart object, else
/// the active layer.
pub(super) fn convert_targets(s: &Session, p: &Value) -> Result<Vec<LayerId>> {
    if p.get("layer").is_some_and(|v| !v.is_null()) {
        return Ok(vec![layer_param(s, p)?]);
    }
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let selected = st.selected_layers();
    let smart_ids: Vec<LayerId> =
        st.doc.walk().into_iter().filter(|(_, _, l)| selected.contains(&l.id) && matches!(l.content, LayerContent::Smart(_))).map(|(_, _, l)| l.id).collect();
    if smart_ids.is_empty() { Ok(vec![layer_param(s, p)?]) } else { Ok(smart_ids) }
}

pub(super) fn convert_to_layers(s: &mut Session, p: &Value) -> Result<Value> {
    let retain = retain_filters(p)?;
    let retain_transforms = match p.get("retainTransforms") {
        None | Some(Value::Null) => true,
        Some(v) => v.as_bool().ok_or_else(|| bad("layer.smartObjects.convertToLayers", "`retainTransforms` must be true or false"))?,
    };
    let (intent, bpc) = (s.color().settings.intent(), s.color().settings.bpc);
    let ids = convert_targets(s, p)?;
    // Refused before anything changes: a smart object under Lock All keeps its contents
    // and its smart filters, as in the reference application (#18460).
    lock_all(s, &ids)?;
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let doc = &st.doc;
    let mut unpacked_layers = Vec::with_capacity(ids.len());
    let mut discarded = 0usize;
    // Copies of one smart object lose the same things: say each once.
    let mut warnings = Vec::<String>::new();
    // Copies of one smart object bring the same patterns: add each once.
    let mut patterns = Vec::<Pattern>::new();
    // Contents keep their stored layer ids, and copies of one smart object hold the same contents: an unpacked
    // layer whose id the document or an earlier result already uses gets a new one.
    let mut used: std::collections::HashSet<LayerId> = doc.walk().into_iter().map(|(_, _, l)| l.id).collect();
    // Link groups are numbered per document too: each converted object's links get groups of their own.
    let mut used_groups: std::collections::HashSet<u64> = doc.walk().into_iter().filter_map(|(_, _, l)| l.link_group).collect();
    for &id in &ids {
        let so = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
        let sm = smart(doc, id)?;
        let (src, lost) = source(s, doc, sm)?;
        for warning in lost {
            if !warnings.contains(&warning) {
                warnings.push(warning);
            }
        }
        // Keeping the filters needs one layer of contents (filters that act on the whole smart object
        // can't be baked into several), as the reference drops them otherwise; only the layer count
        // is needed, so the contents are not converted. A group as the only top-level layer holds
        // several layers, so it unpacks too. Filters the build can't render drop too.
        let one_layer = matches!(src.layers.as_slice(), [only] if !only.is_group());
        let kept = if retain && !sm.smart_filters.is_empty() && one_layer { baked(doc, so)? } else { None };
        let mut out = match kept {
            Some(out) => {
                discarded += unrendered_filters(sm);
                out
            }
            None => {
                let (mut layers, brought, canvas) = contents(s, doc, src, intent, bpc)?;
                for pattern in brought {
                    if !patterns.iter().any(|p| p.id == pattern.id) {
                        patterns.push(pattern);
                    }
                }
                place(s, doc, sm, &mut layers, canvas, retain_transforms)?;
                discarded += sm.smart_filters.len();
                remap_link_groups(&mut layers, &mut used_groups)?;
                unpacked(so, layers)
            }
        };
        crate::image_cmds::for_each_layer(std::slice::from_mut(&mut out), &mut |l| {
            while !used.insert(l.id) {
                l.id = LayerId::fresh();
            }
        });
        unpacked_layers.push((id, out));
    }
    let Some((_, last)) = unpacked_layers.last() else {
        return Err(other("no smart object selected"));
    };
    let (last_id, last_group) = (last.id, last.is_group());
    let converted: Vec<u64> = unpacked_layers.iter().map(|(_, out)| out.id.0).collect();
    s.edit("Convert Smart Object to Layers", |doc, active| {
        for (id, out) in unpacked_layers {
            let path = doc.path_of(id).ok_or(EngineError::NoLayer(id))?;
            *doc.layer_at_mut(&path).ok_or(EngineError::NoLayer(id))? = out;
        }
        doc.patterns.extend(patterns);
        *active = Some(last_id);
        Ok(())
    })?;
    Ok(json!({"layer": last_id.0, "layers": converted, "group": last_group, "discardedSmartFilters": discarded, "warnings": warnings}))
}

/// Preflight transformed SVG shape caches before an operation refreshes their raster caches:
/// together they may take 1 GiB in the document's pixel format, the budget the SVG import
/// itself keeps its layer caches under (several full-canvas shapes in a 24 MP document fit).
fn check_destination_shapes(
    layers: &[Layer],
    transform: photocraft_geom::Affine,
    size: photocraft_geom::Size,
    bytes_per_pixel: usize,
) -> std::result::Result<(), String> {
    const MAX_CACHE_BYTES: u64 = 1 << 30;
    let max_pixels = MAX_CACHE_BYTES / u64::try_from(bytes_per_pixel.max(1)).unwrap_or(u64::MAX);
    let canvas = photocraft_geom::Rect::from_size(size);
    let mut pixels = 0u64;
    let mut pending: Vec<&Layer> = layers.iter().collect();
    while let Some(layer) = pending.pop() {
        pending.extend(layer.children().into_iter().flatten());
        let LayerContent::Shape(shape) = &layer.content else { continue };
        let mut shape = shape.clone();
        crate::vector_cmds::transform_shape(&mut shape, &transform);
        let compiled = photocraft_vector::CompiledShape::new(&shape, photocraft_vector::DEFAULT_TOLERANCE, canvas);
        let area = compiled.bounds().map_or(0, |bounds| bounds.intersect(&canvas).size().area());
        pixels = pixels.checked_add(area).ok_or("The unpacked shape caches exceed the smart-object cache budget")?;
        if pixels > max_pixels {
            return Err("The unpacked shape caches exceed the smart-object cache budget".into());
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "contents_unpack_history_names_tests.rs"]
mod contents_unpack_history_names_tests;

#[cfg(test)]
#[path = "convert_to_layers_multi_tests.rs"]
mod convert_to_layers_multi_tests;

#[cfg(test)]
#[path = "convert_to_layers_filters_tests.rs"]
mod convert_to_layers_filters_tests;

#[cfg(test)]
#[path = "convert_to_layers_transforms_tests.rs"]
mod convert_to_layers_transforms_tests;

#[cfg(test)]
#[path = "convert_to_layers_group_name_tests.rs"]
mod convert_to_layers_group_name_tests;

#[cfg(test)]
#[path = "convert_to_layers_type_resolution_tests.rs"]
mod convert_to_layers_type_resolution_tests;
