use super::rendering::{preview_frame_box, refresh_layer, refresh_link_or_fail, refresh_or_fail, unapplied_filters};
use super::source::{SourceImage, buffer_to_surface, cache_put, in_profile, raster_profile, source_bytes, source_cache_key};
use super::{
    Affine, Arc, BlendMode, Document, EngineError, Homography, Layer, LayerContent, LayerId, PLACED_KEYS, Rect, Result, Session, Size, SmartContentsId,
    SmartObject, SmartSource, Surface, Value, encode_source, json, layer_param, other, source_box, translate_surface,
};
use photocraft_algo::transform::Interp;
use photocraft_doc::{Effect, Fill, FxPaint, VarKind};
use std::collections::HashSet;

/// Rounds float noise off a composed transform (scale 0.1 then 10 should be exactly 1), so
/// repeated transforms land back on exact, lossless placements.
pub(crate) fn snap_affine(a: Affine) -> Affine {
    Affine { m: a.m.map(|v| if (v - v.round()).abs() < 1e-9 { v.round() } else { v }) }
}

/// Where the smart object's source pixels land in the document: its projective map (Distort,
/// Perspective) or its affine transform.
pub fn placement(sm: &SmartObject) -> Homography {
    sm.perspective.map(Homography).unwrap_or_else(|| affine_homography(&sm.transform))
}

/// The box Free Transform and the Move tool's transform controls show on a smart object: its own
/// source rect (the contents' canvas, in source pixels) and that rect's four corners, clockwise
/// from the top left, where the placement puts them. A smart object's box keeps referencing the
/// object's bounds, so after a rotation it reopens aligned to the object, and its fields read
/// relative to the original placement. `None` for anything else (pixel layers, groups, shapes,
/// type, frames), for a warped object (its box is the warp's), when the source can't be read, or
/// when the placement is degenerate or not finite.
pub fn placed_box(doc: &Document, layer: &Layer) -> Option<([f64; 4], [[f64; 2]; 4])> {
    placed_box_with_placement(doc, layer).map(|(s, quad, _)| (s, quad))
}

/// [`placed_box`] with the [`pixel_placement`] its corners come from, all made from one measurement
/// of the source: a linked file that changes between two reads can't give the box and the map two
/// sizes.
pub fn placed_box_with_placement(doc: &Document, layer: &Layer) -> Option<([f64; 4], [[f64; 2]; 4], Homography)> {
    let LayerContent::Smart(sm) = &layer.content else { return None };
    if layer.frame.is_some() || sm.warp.as_ref().is_some_and(|w| !w.is_identity()) {
        return None;
    }
    let s = source_box(doc, sm)?;
    let h = match super::contents::psd_units_fit_measured(doc, sm, s) {
        Some((m, _)) => placement(sm).mul(&affine_homography(&m)),
        None => placement(sm),
    };
    let corners = [(s[0], s[1]), (s[2], s[1]), (s[2], s[3]), (s[0], s[3])];
    let quad = corners.map(|(x, y)| {
        let (px, py) = h.apply(x, y);
        [px, py]
    });
    let finite = s.iter().chain(quad.iter().flatten()).all(|v| v.is_finite());
    // Twice the signed area: a collapsed box (a zero scale) has none.
    let area: f64 = (0..4).map(|i| quad[i][0] * quad[(i + 1) % 4][1] - quad[(i + 1) % 4][0] * quad[i][1]).sum();
    (finite && s[2] > s[0] && s[3] > s[1] && area.abs() > 1e-9).then_some((s, quad, h))
}

/// Where the pixels of the smart object's contents land in the document: its [`placement`], restated
/// for a layer a PSD places by another stored size than its contents' pixel size (#27064).
pub fn pixel_placement(doc: &Document, sm: &SmartObject) -> Homography {
    match super::contents::psd_units_fit(doc, sm) {
        Some((m, _)) => placement(sm).mul(&affine_homography(&m)),
        None => placement(sm),
    }
}

/// The [`pixel_placement`] of an object without Distort or Perspective, as the affine it is, with
/// the box of its source, both from one measurement of the source (a linked file read twice may
/// have changed between the reads). `None` when the source can't be read.
pub(crate) fn pixel_transform_and_box(doc: &Document, sm: &SmartObject) -> Option<(Affine, [f64; 4])> {
    let b = source_box(doc, sm)?;
    let pose = super::contents::psd_units_fit_measured(doc, sm, b).map_or(sm.transform, |(m, _)| sm.transform.mul(&m));
    Some((pose, b))
}

/// The box of the smart object's contents in the units its [`placement`] and warp are in: the
/// contents' pixels, or the stored size of a PSD record that still differs from them (#27064).
pub(crate) fn placement_box(doc: &Document, sm: &SmartObject) -> Option<[f64; 4]> {
    // Measured once: the fit is made from this very box, as a linked file read twice may have changed.
    let b = source_box(doc, sm)?;
    let Some((m, _)) = super::contents::psd_units_fit_measured(doc, sm, b) else { return Some(b) };
    let h = affine_homography(&m);
    let ((x0, y0), (x1, y1)) = (h.apply(b[0], b[1]), h.apply(b[2], b[3]));
    Some([x0, y0, x1, y1])
}

pub(crate) fn affine_homography(a: &Affine) -> Homography {
    let [a, b, c, d, e, f] = a.m;
    Homography([a, c, e, b, d, f, 0.0, 0.0, 1.0])
}

/// Sets where the source lands. An affine map is stored exactly in `transform` (no
/// `perspective`); a projective one in `perspective`, with `transform` its affine approximation at
/// the source origin (for code that only needs scale and position).
pub(crate) fn set_placement(sm: &mut SmartObject, h: Homography) {
    let m = h.0;
    let n = if m[8].abs() > 1e-12 { m.map(|v| v / m[8]) } else { m };
    if n[6].abs() < 1e-12 && n[7].abs() < 1e-12 {
        sm.transform = snap_affine(Affine { m: [n[0], n[3], n[1], n[4], n[2], n[5]] });
        sm.perspective = None;
        return;
    }
    let h = Homography(n);
    let (o, x, y) = (h.apply(0.0, 0.0), h.apply(1.0, 0.0), h.apply(0.0, 1.0));
    sm.transform = Affine { m: [x.0 - o.0, x.1 - o.1, y.0 - o.0, y.1 - o.1, o.0, o.1] };
    sm.perspective = Some(n);
}

/// Composes `a` (document → document) onto the smart object's placement.
pub(crate) fn transform_placement(sm: &mut SmartObject, a: &Affine) {
    match sm.perspective {
        None => sm.transform = snap_affine(a.mul(&sm.transform)),
        Some(_) => set_placement(sm, affine_homography(a).mul(&placement(sm))),
    }
}

/// Draws the smart objects in the trees of the just moved layers `ids` anew where General › Image Interpolation
/// (`preference`) is no longer the method they were drawn with (#28338). While it is the same, a whole-pixel move keeps
/// the pixels; so it does for an object drawn with plain Bicubic or with no method on record, while the preference is
/// any bicubic (#28339). So do an object with a method of its own, one that can't be re-rendered, and one that Lock All (its own or a
/// group's) keeps as it is. A linked file that has another size than the object was measured at stays out of date after
/// the move, for Link Watch to centre the object. Says whether it drew any.
pub(crate) fn redraw_moved(doc: &mut Document, ids: &[LayerId], preference: Interp) -> bool {
    let mut stale = Vec::new();
    let mut pending: Vec<&Layer> = ids.iter().filter_map(|id| doc.layer(*id)).collect();
    while let Some(l) = pending.pop() {
        // An object with no method on record (one from another application's file), or with plain Bicubic on record (the
        // method `edit.transform` stored for every transform before the variants, #28338), counts as Bicubic whichever bicubic
        // the preference names: its first move keeps the pixels it has.
        let differs = |sm: &SmartObject| match sm.drawn_interpolation.unwrap_or(Interp::Bicubic) {
            Interp::Bicubic => preference.without_variants() != Interp::Bicubic,
            drawn => drawn != preference,
        };
        if matches!(&l.content, LayerContent::Smart(sm) if sm.interpolation.is_none() && differs(sm)) && !doc.effective_locks(l.id).all {
            stale.push(l.id);
        }
        pending.extend(l.children().into_iter().flatten());
    }
    let mut drawn = Vec::new();
    for id in stale {
        let Some(mut l) = doc.layer(id).cloned() else { continue };
        // The move shifted its masks along. The new method can draw it in another box, which they move onto too; the
        // copy that holds them is kept only when the object is drawn.
        if crate::transform_cmds::follow_redraw(doc, &mut l, preference).is_err() {
            continue;
        }
        if let LayerContent::Smart(sm) = &mut l.content {
            sm.drawn_interpolation = Some(preference);
        }
        // An unreadable source or a filter that can't be applied: the moved pixels stay, as after a transform.
        if matches!(refresh_layer(doc, &mut l), Ok(true))
            && let Some(dst) = doc.layer_mut(id)
        {
            *dst = l;
            drawn.push(id);
        }
    }
    if drawn.is_empty() {
        return false;
    }
    // A linked file's read is recorded once for all the layers that show it: while one of them keeps its pixels, the
    // file stays as out of date as it was. So it does while one of them was measured at another size than the file has
    // now: the move draws the file, but only an update of the link (Link Watch) centres the object on its old middle and
    // stores the new size, and it acts on a file that is out of date.
    for (_, layers) in crate::link_watch::linked_files(doc) {
        if let Some(&first) = layers.first()
            && layers.iter().all(|&id| drawn.contains(&LayerId(id)))
            && !layers.iter().any(|&id| resized_source(doc, LayerId(id)))
        {
            crate::link_watch::record_read(doc, LayerId(first));
        }
    }
    true
}

/// Whether smart object `id` was measured at another size than its source has now. A source that can't be read counts
/// as resized: nothing is known of what it shows.
fn resized_source(doc: &Document, id: LayerId) -> bool {
    let Some(LayerContent::Smart(sm)) = doc.layer(id).map(|l| &l.content) else { return false };
    let Some(measured) = sm.source_size else { return false };
    super::rendering::source_frame_size(doc, sm) != Some(measured)
}

/// Moves a smart object by whole pixels without re-rendering.
pub(crate) fn shift_smart(sm: &mut SmartObject, dx: i32, dy: i32) {
    transform_placement(sm, &Affine::translate(dx as f64, dy as f64));
    if let Some(c) = &mut sm.cache {
        *c = crate::layer_multi_cmds::shift_surface(c, dx, dy);
    }
    if let Some(m) = &mut sm.filter_mask {
        m.surface = crate::layer_multi_cmds::shift_surface(&m.surface, dx, dy);
    }
}

/// Layer ▸ Smart Objects ▸ Reset Transform, and the same item of the Layers panel menu (#11662):
/// the placement goes back to 100 % of the current contents' own size with rotation, skew, Distort,
/// Perspective **and Warp** cleared, centred where the object sits. Measured in the reference
/// application 2026-11-06 (see the #11675 discussion): a smart object warped with Arc 50, rotated
/// and scaled came back with no warp at all, at its contents' own size, unrotated, and centred on
/// the average of its four corners. The smart filters stay.
///
/// The step needs the contents re-rendered from their source: a stack whose filters can't all be
/// applied, or a source that can't be read, refuses it whole rather than recording the old (still
/// warped) pixels under a placement that no longer describes them.
pub(super) fn reset_transform(s: &mut Session, p: &Value) -> Result<Value> {
    let id = layer_param(s, p)?;
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let LayerContent::Smart(sm) = &st.doc.layer(id).ok_or(EngineError::NoLayer(id))?.content else {
        return Err(other("the layer is not a smart object"));
    };
    // Checked before anything changes, so a filter PhotoCraft doesn't have (kept verbatim from a
    // PSD) leaves the document as it was, as `layer.smartObjects.updateModifiedContent` insists on
    // a re-render too.
    let stuck = unapplied_filters(sm);
    if let Some(name) = stuck.first() {
        return Err(other(format!("the {name} smart filter is not supported, so the smart object's transform can't be reset")));
    }
    // In the contents' pixels, as the re-render below places it.
    let mut in_pixels = sm.clone();
    // Measured once: a linked file read twice may have changed between the reads.
    let measured = preview_frame_box(&st.doc, sm).or_else(|| source_box(&st.doc, sm));
    super::contents::restate_keeping_record(&mut in_pixels, |_| measured);
    let sm = &in_pixels;
    // Already at 100 %, unrotated, unskewed, without Distort, Perspective or Warp (a whole-pixel move
    // is no transform: the reset keeps the object where it sits): the reference application leaves
    // the item enabled and changes nothing, adding no History state (#18286), so the document's
    // changed flag stays as it was too. Checked after the refusals the step has always made (a filter
    // it can't apply, a layer locked in place), which stay as they were.
    if sm.warp.is_none() && sm.perspective.is_none() && sm.transform.m[..4] == [1.0, 0.0, 0.0, 1.0] {
        if crate::transform_cmds::locked_for_transform(&st.doc, id) {
            let name = st.doc.layer(id).map_or("", |l| l.name.as_str());
            return Err(other(format!("layer \"{name}\" is locked")));
        }
        return Ok(json!({"layer": id.0, "transform": sm.transform.m}));
    }
    // The contents' own box in source pixels: 100 % maps it one-to-one onto the document.
    // A native vector's preview frame carries its exact (possibly fractional) size, matching
    // `psd_units_fit` so rebasing `Sz  ` does not diverge from `preview_frame_box`.
    let [x0, y0, x1, y1] = measured.ok_or_else(|| other("the smart object's contents are unavailable"))?;
    let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    let old = placement(sm);
    // The object stays where it is: the average of the placement's four corners, which is its
    // centre for an affine placement and the quad's centre once Distort or Perspective bent it.
    let (mut sx, mut sy) = (0.0, 0.0);
    for (u, v) in [(x0, y0), (x1, y0), (x1, y1), (x0, y1)] {
        let (px, py) = old.apply(u, v);
        sx += px;
        sy += py;
    }
    let (dx, dy) = (sx / 4.0 - cx, sy / 4.0 - cy);
    let to = Affine { m: [1.0, 0.0, 0.0, 1.0, dx, dy] };
    let new = affine_homography(&to);
    // Everything the accumulated transform moved the pixels by, so the linked masks and the Smart
    // Filter mask follow the placement back as they do under Free Transform.
    let rel = new.mul(&old.inverse().ok_or_else(|| other("the smart object has a degenerate transform"))?);
    if ![dx, dy, cx, cy].iter().all(|v| v.is_finite()) || !rel.0.iter().all(|v| v.is_finite()) {
        return Err(other("the smart object's placement is not a usable transform"));
    }
    // The History state is plural, the entry is not (#18285).
    s.edit("Reset Transforms", |doc, _| {
        let old_raw = super::smart(doc, id)?.psd_raw.clone();
        // The Warp is part of what the reference takes back, so the re-render below starts from the
        // unwarped contents. How far a painted Smart Filter mask should follow a cleared warp is
        // unmeasured: here it follows the placement, as it does under Free Transform.
        crate::transform_cmds::reset_by_map(doc, id, &rel)?;
        // Required, not best-effort: `reset_by_map` re-renders too, but falls back to the old
        // pixels when that isn't possible. `Session::edit` runs this on a copy, so an `Err` here
        // records no step and leaves the document exactly as it was. The state is unchanged since
        // that render, so the guarded refresh answers from the stack cache rather than placing the
        // contents a second time.
        if matches!(super::smart(doc, id)?.source, SmartSource::Linked { .. }) {
            refresh_link_or_fail(doc, id, false)?;
            // Drawn from a linked file that was replaced by one of another size since it was measured:
            // the placement and the record would describe the old one. (A preview's exact frame may
            // differ from its whole-pixel canvas by less than one.)
            if let Some(drawn) = super::smart(doc, id)?.source_size
                && ((f64::from(drawn.width) - (x1 - x0)).abs() >= 1.0 || (f64::from(drawn.height) - (y1 - y0)).abs() >= 1.0)
            {
                return Err(other("the linked file changed while its transform was being reset; try again"));
            }
        } else {
            refresh_or_fail(doc, id)?;
        }
        // `new ∘ old⁻¹ ∘ old` only lands on the reset map to within float noise, and could leave a
        // Distort placement behind as a nearly affine one: store the exact map. Resetting also
        // establishes source-pixel coordinates (`preview_frame_box` or `source_box`), so rebase
        // `Sz  ` on every retained PSD placed block (`psd_raw` and `SoLd`/`SoLE` in `psd_blocks`)
        // without discarding source-selection metadata (`PgNm`, `Crop`, etc.).
        let size = (x1 - x0, y1 - y0);
        if let Some(layer) = doc.layer_mut(id) {
            let mut new_raw = None;
            if let LayerContent::Smart(sm) = &mut layer.content {
                set_placement(sm, new);
                super::contents::rebase_record(sm, [x0, y0, x1, y1]);
                new_raw = sm.psd_raw.clone();
            }
            super::contents::rebase_placed_blocks(&mut layer.psd_blocks, old_raw.as_ref(), new_raw.as_ref(), size);
        }
        Ok(json!({"layer": id.0, "transform": to.m}))
    })
}

/// Forget PSD placed-layer data that no longer describes the smart object (its source changed):
/// PSD export then writes fresh placed-layer blocks and embeds the new source.
pub fn detach_psd(l: &mut Layer) {
    if let LayerContent::Smart(sm) = &mut l.content {
        sm.psd_raw = None;
    }
    l.psd_blocks.retain(|(k, _)| !PLACED_KEYS.contains(&k));
}

// ---------- conversion ----------

/// Moves a layer (any kind) by whole pixels without re-rendering anything.
pub(super) fn shift_layer(l: &mut Layer, dx: i32, dy: i32) {
    if dx == 0 && dy == 0 {
        return;
    }
    let a = Affine::translate(dx as f64, dy as f64);
    let mv = |s: &Surface| translate_surface(s, dx, dy);
    if let Some(m) = &mut l.mask {
        m.surface = mv(&m.surface);
    }
    if let Some(vm) = &mut l.vector_mask {
        vm.path = vm.path.transform(&a);
    }
    if let Some(fc) = &mut l.fill_cache {
        fc.surface = mv(&fc.surface);
    }
    // A generative layer moves whole, so picking another variation shows it in the same place.
    if let Some(g) = &mut l.generative {
        for v in &mut Arc::make_mut(g).variations {
            *v = mv(v);
        }
    }
    match &mut l.content {
        LayerContent::Raster(s) => *s = mv(s),
        LayerContent::Text(t) => {
            t.transform = a.mul(&t.transform);
            if let Some(c) = &mut t.cache {
                *c = mv(c);
            }
        }
        LayerContent::Shape(sh) => {
            crate::vector_cmds::transform_shape(sh, &a);
            if let Some(c) = &mut sh.cache {
                *c = mv(c);
            }
        }
        LayerContent::Smart(sm) => shift_smart(sm, dx, dy),
        LayerContent::Group(g) => g.children.iter_mut().for_each(|c| shift_layer(c, dx, dy)),
        LayerContent::Adjustment(_) | LayerContent::Fill(_) | LayerContent::Filter(_) => {}
    }
}

fn subtree_bounds(l: &Layer, canvas: Rect, extend: bool, has_fx: &mut bool) -> Rect {
    // Keep hidden content in the embedded document without allocating a render for it.
    if !l.visible {
        return Rect::EMPTY;
    }
    *has_fx |= l.effects.enabled && !l.effects.items.is_empty();
    match &l.content {
        LayerContent::Group(g) => g.children.iter().map(|c| subtree_bounds(c, canvas, extend, has_fx)).fold(Rect::EMPTY, |a, b| a.union(&b)),
        LayerContent::Fill(_) if extend => photocraft_compose::bounded_fill_mask_area(l).map_or(canvas, |bounds| canvas.union(&bounds)),
        LayerContent::Fill(_) | LayerContent::Adjustment(_) | LayerContent::Filter(_) => canvas,
        _ => l.surface().map_or(Rect::EMPTY, Surface::content_bounds),
    }
}

/// Extend only the conversion copy of a shape's cache. Keep the document's gradient frame
/// and its existing pixels, including imported renders, on the original canvas.
fn extend_shape_cache(sh: &mut photocraft_doc::ShapeLayer, doc: &Document) -> Result<()> {
    let (canvas, format) = (doc.bounds(), doc.pixel_format());
    let Some(reach) = photocraft_compose::shape_render_reach(sh).filter(|reach| !canvas.contains_rect(reach)) else { return Ok(()) };
    if sh.has_soft_mask() {
        crate::allocation::check_dense(reach, 16, "rendering a shape for Smart Object conversion")?;
    }
    let compiled = photocraft_compose::shape_paint::compile_shape(doc, sh, photocraft_vector::DEFAULT_TOLERANCE, reach);
    let Some(bounds) = compiled.bounds().filter(|bounds| !canvas.contains_rect(bounds)) else { return Ok(()) };
    let check = |rect| crate::allocation::check_dense(rect, 32, "rendering a shape for Smart Object conversion");
    let format = sh.cache.as_ref().map_or(format, Surface::format);
    let Some(cache) = &mut sh.cache else {
        check(bounds)?;
        sh.cache = Some(compiled.render(format, bounds));
        return Ok(());
    };
    let inside = bounds.intersect(&canvas);
    let outside = if inside.is_empty() {
        [bounds, Rect::EMPTY, Rect::EMPTY, Rect::EMPTY]
    } else {
        [
            Rect::new(bounds.x0, bounds.y0, bounds.x1, inside.y0),
            Rect::new(bounds.x0, inside.y1, bounds.x1, bounds.y1),
            Rect::new(bounds.x0, inside.y0, inside.x0, inside.y1),
            Rect::new(inside.x1, inside.y0, bounds.x1, inside.y1),
        ]
    };
    for strip in outside.into_iter().filter(|strip| !strip.is_empty()) {
        // Only the strip is rendered: a large shape a little past the canvas needs little memory.
        check(strip)?;
        let pixels = compiled.render(format, strip);
        for (coord, tile) in pixels.tiles() {
            let tile_rect = coord.rect();
            if strip.contains_rect(&tile_rect) {
                cache.put_tiles([(*coord, tile.clone())]);
            } else {
                let patch = tile_rect.intersect(&strip);
                cache.try_write_region(patch, &pixels.try_read_region(patch)?)?;
            }
        }
    }
    Ok(())
}

fn extend_conversion_shapes(layer: &mut Layer, doc: &Document) -> Result<()> {
    if !layer.visible {
        return Ok(());
    }
    match &mut layer.content {
        LayerContent::Shape(sh) => extend_shape_cache(sh, doc)?,
        LayerContent::Group(group) => {
            for child in &mut group.children {
                extend_conversion_shapes(child, doc)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// Whether a visible Fill layer laid out from the canvas (a gradient or a pattern, not a solid
/// colour) is among `layers` or inside their visible groups.
fn holds_canvas_laid_fill(layers: &[Layer]) -> bool {
    layers
        .iter()
        .filter(|l| l.visible)
        .any(|l| matches!(l.content, LayerContent::Fill(Fill::Gradient { .. } | Fill::Pattern { .. })) || l.children().is_some_and(holds_canvas_laid_fill))
}

/// Whether the paint of the layer or of its effects is laid out over the canvas and not in the layer's own frame, so that a
/// smaller canvas would stretch or move it.
fn painted_over_canvas(l: &Layer) -> bool {
    let over_canvas = |fill: &Fill| matches!(fill, Fill::Gradient { align: false, .. } | Fill::Pattern { link: false, .. });
    // A gradient of an effect spans the layer's effects frame, which is the canvas for a group whose layer mask reveals
    // everything and holds no pixels: the effects of such a group, patterns linked with it too, are laid out over the canvas.
    if photocraft_compose::reveal_all_group_mask(l) && photocraft_compose::effects::spans_frame(l) {
        return true;
    }
    let pattern_over_canvas = |effect: &Effect| match effect {
        Effect::PatternOverlay { link, .. } => !link,
        Effect::Stroke(stroke) => matches!(stroke.paint, FxPaint::Pattern { .. }) && !stroke.fill.link,
        Effect::BevelEmboss(bevel) => bevel.texture.as_ref().is_some_and(|texture| !texture.link),
        _ => false,
    };
    if l.effects.enabled && l.effects.items.iter().any(|effect| effect.enabled() && pattern_over_canvas(effect)) {
        return true;
    }
    match &l.content {
        // The frame of a Fill layer without a mask is the canvas, also when the paint is aligned with the layer.
        LayerContent::Fill(fill) => !matches!(fill, Fill::Solid(_)),
        LayerContent::Shape(shape) => shape.fill.as_ref().is_some_and(over_canvas) || shape.stroke.as_ref().is_some_and(|stroke| over_canvas(&stroke.paint)),
        _ => false,
    }
}

fn any_layer(l: &Layer, f: &dyn Fn(&Layer) -> bool) -> bool {
    f(l) || l.children().is_some_and(|c| c.iter().any(|c| any_layer(c, f)))
}

/// Adds the ids of `l` and of every layer inside it to `out`.
fn subtree_ids(l: &Layer, out: &mut HashSet<LayerId>) {
    out.insert(l.id);
    l.children().into_iter().flatten().for_each(|c| subtree_ids(c, out));
}

/// Builds the smart-object layer replacing `l` in `doc`: the layer (with its mask, effects and
/// fill opacity) becomes a nested document cropped to its rendered bounds; visibility, opacity,
/// blend mode, clipping and label stay on the smart layer. The cache is the exact composite, so
/// the document looks the same before and after.
pub fn layer_to_smart(doc: &Document, l: &Layer) -> Result<Layer> {
    single_layer_to_smart(doc, l, false, |inner| layers_to_smart(doc, &l.name, vec![inner]))
}

/// Convert to Smart Object's build (#18463): the layer's own opacity and blend mode move into the
/// contents and the smart object is left at 100 % with that blend mode. The cache is the exact
/// composite, so the document looks the same before and after (except for an adjustment layer or a
/// group that holds one, see [`converted_layers`]).
fn layer_to_smart_folding_presentation(doc: &Document, l: &Layer) -> Result<Layer> {
    single_layer_to_smart(doc, l, true, |inner| converted_layers(doc, &l.name, vec![inner]))
}

/// [`layers_to_smart`] for the Convert to Smart Object command: layers that render nothing still
/// convert when an adjustment layer is among them (or in a group among them), to contents of the
/// canvas size (#30215). Inside, the adjustment has nothing below it to change, so the new smart
/// object is transparent and the layers below show unadjusted, as in the reference application.
fn converted_layers(doc: &Document, name: &str, layers: Vec<Layer>) -> Result<Layer> {
    let adjusts = layers.iter().any(|l| any_layer(l, &|x| matches!(x.content, LayerContent::Adjustment(_))));
    build_smart(doc, name, layers, adjusts.then(|| doc.bounds()))
}

/// The empty Smart Object used by Frame from Layers. With no ink to crop, keep the document size
/// and a transparent cache, but keep the presentation on the smart layer as ordinary frame
/// conversion does.
pub(crate) fn empty_layer_to_smart(doc: &Document, l: &Layer) -> Result<Layer> {
    single_layer_to_smart(doc, l, false, |inner| {
        let mut source = Document::new(format!("{}.pcraft", l.name), doc.size, doc.mode, doc.depth);
        source.resolution_dpi = doc.resolution_dpi;
        source.icc_profile = doc.icc_profile.clone();
        source.global_light = doc.global_light;
        source.patterns = doc.patterns.clone();
        source.layers.push(inner);
        let bytes = Arc::new(encode_source(&source)?);
        let source = SmartSource::Embedded { file_name: source.name, bytes };
        let cache = Surface::new(doc.pixel_format());
        Ok(Layer::new(&l.name, LayerContent::Smart(SmartObject::new(source, Affine::IDENTITY, Some(cache)))))
    })
}

/// The layer `l` as the contents of the smart object it converts to: what stays on the smart
/// layer (visibility, clipping, locks, and unless `fold_presentation` keeps them inside, opacity
/// and blend) is reset inside.
fn smart_contents_layer(l: &Layer, background: bool, fold_presentation: bool) -> Layer {
    let mut inner = l.clone();
    inner.visible = true;
    if !fold_presentation {
        inner.opacity = 1.0;
        if !(inner.is_group() && inner.blend == BlendMode::PassThrough) {
            inner.blend = BlendMode::Normal;
        }
    }
    inner.clipped = false;
    inner.locks = Default::default();
    if background {
        inner.name = "Layer 0".into();
    }
    inner
}

/// Whether converting `l` has any rendered contents, with the same masks, effects and
/// fill opacity as [`layer_to_smart`]. Layer opacity, visibility and clipping stay outside
/// the embedded contents and do not make a convertible layer empty.
pub fn layer_has_smart_content(doc: &Document, l: &Layer) -> Result<bool> {
    let (_, region, buf) = render_smart_contents(doc, &l.name, vec![smart_contents_layer(l, doc.is_background(l.id), false)])?;
    // The compositor refuses an oversized render with an empty-rect buffer. Keep the
    // conversion's error in that case rather than treating an unrendered layer as empty.
    if buf.rect != region {
        return Err(other("the layer is empty, so there is nothing to convert"));
    }
    Ok(buf.px.iter().any(|p| p[3] > 0.0))
}

fn single_layer_to_smart(doc: &Document, l: &Layer, fold_presentation: bool, build: impl FnOnce(Layer) -> Result<Layer>) -> Result<Layer> {
    let background = doc.is_background(l.id);
    let mut out = build(smart_contents_layer(l, background, fold_presentation))?;
    if background {
        out.name = "Layer 0".into();
    }
    out.visible = l.visible;
    out.opacity = if fold_presentation { 1.0 } else { l.opacity };
    out.blend = if l.blend == BlendMode::PassThrough { BlendMode::Normal } else { l.blend };
    out.clipped = l.clipped;
    out.label = l.label;
    if !background {
        out.locks = l.locks;
    }
    Ok(out)
}

fn render_smart_contents(doc: &Document, name: &str, mut layers: Vec<Layer>) -> Result<(Document, Rect, photocraft_compose::Buffer)> {
    let canvas = doc.bounds();
    let mut sub = Document::new(format!("{name}.pcraft"), doc.size, doc.mode, doc.depth);
    sub.resolution_dpi = doc.resolution_dpi;
    sub.icc_profile = doc.icc_profile.clone();
    sub.global_light = doc.global_light;
    // Pattern fills and pattern layer effects reference document-level patterns by ID.
    // Preserve those resources in the embedded document before rendering or saving it.
    sub.patterns = doc.patterns.clone();
    if layers.iter().any(|l| any_layer(l, &|x| matches!(x.content, LayerContent::Smart(_)))) {
        // Nested PSD placed layers find their embedded files here.
        sub.metadata.psd_global_blocks = doc.metadata.psd_global_blocks.clone();
    }
    // A filter layer lays its grid from the canvas origin and repeats the canvas's edges. Contents
    // grown past the canvas would have another origin and other edges, so they would render other
    // pixels than the picture being converted: vectors under a filter stay on the canvas.
    // A gradient or pattern Fill layer is laid out from the canvas too, so it would stretch or move.
    let extend = !photocraft_compose::filter_layer::holds_filter(&layers) && !holds_canvas_laid_fill(&layers);
    let mut has_fx = false;
    // What the conversion covered before shapes and fills were grown: the canvas and the pixels the
    // layers already hold. It is never refused here, so a layer converts as it always did.
    let clipped = layers.iter().map(|l| subtree_bounds(l, canvas, false, &mut has_fx)).fold(canvas, |a, b| a.union(&b));
    let mut region = clipped.inflate(if has_fx { 256 } else { 0 });
    if extend {
        // Growing the contents past the canvas is best effort: when the grown shapes, or the region
        // they make, do not fit the dense budget, the conversion keeps the layers as they are and
        // clips them at the canvas, as it did before.
        let cmyk = photocraft_compose::cmyk_space(doc);
        let mut grown = layers.clone();
        let extended = photocraft_color::convert::with_cmyk_space(cmyk.as_ref(), || grown.iter_mut().try_for_each(|l| extend_conversion_shapes(l, doc)));
        if extended.is_ok() {
            let mut grown_fx = false;
            let bounds = grown.iter().map(|l| subtree_bounds(l, canvas, true, &mut grown_fx)).fold(canvas, |a, b| a.union(&b));
            let grown_region = bounds.inflate(if grown_fx { 256 } else { 0 });
            // Only a region the growing made larger is checked: what the layers already held is not.
            if grown_region == region || crate::allocation::check_dense(grown_region, 16, "converting to a Smart Object").is_ok() {
                layers = grown;
                region = grown_region;
            }
        }
    }
    let ids: Vec<_> = layers.iter().map(|l| l.id).collect();
    sub.layers = layers.into();
    sub.mark_from_artboard(doc, ids);

    let buf = photocraft_compose::render(&sub, region);
    Ok((sub, region, buf))
}

/// Builds a smart-object layer named `name` whose nested document holds `layers` (bottom to top)
/// at its top level, as Photoshop does when several layers are converted: no wrapper group. The
/// nested document is cropped to the rendered bounds and the cache is the exact composite (the
/// same as the layers inside a pass-through group). The smart layer is visible, opaque and Normal.
pub fn layers_to_smart(doc: &Document, name: &str, layers: Vec<Layer>) -> Result<Layer> {
    build_smart(doc, name, layers, None)
}

/// The layers `ids` of `doc` as a document of their own, for a graphic of the Libraries panel (#31322): cropped to what they
/// show, as Convert to Smart Object crops its contents, but to the canvas when their paint depends on it. Hidden layers stay hidden
/// beside one that shows, which they could cover, and are shown when there would be nothing to see else.
pub(crate) fn document_of_layers(doc: &Document, name: &str, ids: &[LayerId]) -> Result<Document> {
    let layer = |id: &LayerId| doc.layer(*id).ok_or(EngineError::NoLayer(*id));
    let mut layers = if let [only] = ids {
        vec![smart_contents_layer(layer(only)?, doc.is_background(*only), true)]
    } else {
        let mut layers = ids.iter().map(|id| layer(id).cloned()).collect::<Result<Vec<_>>>()?;
        if clipped_to_one_base(&doc.layers, ids) {
            layers.iter_mut().for_each(|l| l.clipped = false);
        }
        layers
    };
    let hidden = layers.iter().any(|l| !l.visible);
    let mut contents = cropped_contents(doc, name, layers.clone(), None, &painted_over_canvas)?;
    let sees_nothing = match &contents {
        // A layer at 0 % opacity has bounds, but it does not show.
        Contents::Shown(_, _, render) => alpha_bounds(render, render.rect).is_empty(),
        Contents::Empty => true,
        Contents::TooLarge => false,
    };
    if hidden && sees_nothing {
        layers.iter_mut().for_each(|l| l.visible = true);
        contents = cropped_contents(doc, name, layers, None, &painted_over_canvas)?;
    }
    match contents {
        Contents::Shown(contents, ..) => Ok(*contents),
        Contents::Empty => Err(other("there is nothing to see on the layer")),
        Contents::TooLarge => Err(other("the layers are too large to keep in a library")),
    }
}

/// [`layers_to_smart`], with the bounds the contents get when `layers` render nothing (`None`: an error).
fn build_smart(doc: &Document, name: &str, layers: Vec<Layer>, empty_bounds: Option<Rect>) -> Result<Layer> {
    let Contents::Shown(sub, b, buf) = cropped_contents(doc, name, layers, empty_bounds, &|_| false)? else {
        return Err(other("the layer is empty, so there is nothing to convert"));
    };
    let fmt = doc.pixel_format();
    let mut cache = buffer_to_surface(&buf, fmt);
    cache = photocraft_algo::resample::crop_surface(&cache, b);
    cache.prune();

    let bytes = encode_source(&sub)?;
    let mut contents = translate_surface(&cache, -b.x0, -b.y0);
    // A CMYK or Lab document composites its contents natively when the source renders again (a cold cache),
    // so the seed does the same: through the RGBA buffer the inks would change on the first translation (#23742).
    if matches!(doc.mode, photocraft_doc::ColorMode::Cmyk | photocraft_doc::ColorMode::Lab)
        && let Ok(native) = super::source::flattened_source(&sub, fmt, None)
        && native.format() == fmt
    {
        cache = translate_surface(&native, b.x0, b.y0);
        contents = native;
    }
    // The encoded native document is non-SVG; match the classified render/bounds path.
    cache_put(
        in_profile(source_cache_key(&sub.name, &bytes, fmt, Some(false)), &raster_profile(doc)),
        SourceImage { surface: Arc::new(contents), bounds: sub.bounds() },
    );

    let source = SmartSource::Embedded { file_name: sub.name.clone(), bytes: Arc::new(bytes) };
    Ok(Layer::new(name, LayerContent::Smart(SmartObject::new(source, Affine::translate(b.x0 as f64, b.y0 as f64), Some(cache)))))
}

/// What [`cropped_contents`] makes of some layers.
enum Contents {
    /// Their document, its bounds in the document they come from and the render these were found in.
    Shown(Box<Document>, Rect, photocraft_compose::Buffer),
    Empty,
    /// The compositor refused to render them.
    TooLarge,
}

/// The document a smart object keeps `layers` in, cropped to what they show, or to `empty_bounds` when they show nothing. With a
/// layer that `keeps_canvas` nothing is cropped.
fn cropped_contents(doc: &Document, name: &str, layers: Vec<Layer>, empty_bounds: Option<Rect>, keeps_canvas: &dyn Fn(&Layer) -> bool) -> Result<Contents> {
    let (mut sub, region, buf) = render_smart_contents(doc, name, layers)?;
    let mut b = alpha_bounds(&buf, region);
    if b.is_empty() && sub.layers.iter().any(|l| l.opacity <= 0.0) {
        // A layer at 0 % opacity renders nothing but still has content (#18463 keeps its opacity
        // inside the contents): find the bounds as if it were opaque.
        let mut probe = sub.clone();
        probe.layers.iter_mut().for_each(|l| l.opacity = 1.0);
        b = alpha_bounds(&photocraft_compose::render(&probe, region), region);
    }
    if b.is_empty() {
        // The compositor refuses an oversized render with an empty-rect buffer: that is not an empty layer.
        if buf.rect != region {
            return Ok(Contents::TooLarge);
        }
        let Some(bounds) = empty_bounds else { return Ok(Contents::Empty) };
        b = bounds;
    }
    // A filter layer reads the canvas it is on (Mosaic lays its grid from the canvas origin, a
    // blur repeats the canvas's edges): the contents keep the whole region uncropped, so they
    // render what the cache holds.
    if sub.layers.iter().any(|l| any_layer(l, &|x| matches!(x.content, LayerContent::Filter(_)))) {
        b = region;
    }
    if sub.layers.iter().any(|l| any_layer(l, keeps_canvas)) {
        b = doc.bounds();
    }
    sub.layers.iter_mut().for_each(|l| shift_layer(l, -b.x0, -b.y0));
    sub.size = Size::new(b.width(), b.height());
    Ok(Contents::Shown(Box::new(sub), b, buf))
}

/// The bounds of the pixels in `buf` (covering `region`) with any coverage.
fn alpha_bounds(buf: &photocraft_compose::Buffer, region: Rect) -> Rect {
    let w = region.width() as usize;
    let mut b = Rect::EMPTY;
    for (i, p) in buf.px.iter().enumerate() {
        if p[3] > 0.0 {
            let (x, y) = (region.x0 + (i % w) as i32, region.y0 + (i / w) as i32);
            b = b.union(&Rect::new(x, y, x + 1, y + 1));
        }
    }
    b
}

/// The layers Convert to Smart Object wraps: the layer `p` names, else the selection.
pub(super) fn convert_targets(s: &Session, p: &Value) -> Result<Vec<LayerId>> {
    Ok(match crate::commands::explicit_layer(s, p)? {
        Some(id) => vec![id],
        None => crate::layer_multi_cmds::selected(s),
    })
}

/// Whether the layers `ids` are all clipped to the same layer: siblings with only clipped layers between them.
fn clipped_to_one_base(siblings: &[Layer], ids: &[LayerId]) -> bool {
    let picked = |l: &Layer| ids.contains(&l.id);
    match (siblings.iter().position(picked), siblings.iter().rposition(picked)) {
        (Some(first), Some(last)) => {
            let run = &siblings[first..=last];
            run.iter().all(|l| l.clipped) && run.iter().filter(|l| picked(l)).count() == ids.len()
        }
        _ => siblings.iter().filter_map(Layer::children).any(|c| clipped_to_one_base(c, ids)),
    }
}

pub(super) fn convert(s: &mut Session, p: &Value) -> Result<Value> {
    let ids = convert_targets(s, p)?;
    super::lock_all(s, &ids)?;
    refuse_open_contents(s, &ids)?;
    let new_id = s.edit("Convert to Smart Object", |doc, active| {
        let ids = crate::layer_multi_cmds::top_level(doc, &ids);
        let new_id = if let [only] = ids[..] {
            convert_layer(doc, only)?
        } else {
            let top = *ids.last().ok_or_else(|| other("no layer selected"))?;
            let l = doc.layer(top).ok_or(EngineError::NoLayer(top))?;
            let mut children = ids.iter().map(|id| doc.layer(*id).cloned().ok_or(EngineError::NoLayer(*id))).collect::<Result<Vec<_>>>()?;
            // Layers clipped to one base leave it outside: the smart object is clipped to it in their
            // place, as measured, so a clipped layer above them keeps its base (#30215).
            let clipped = clipped_to_one_base(&doc.layers, &ids);
            if clipped {
                children.iter_mut().for_each(|c| c.clipped = false);
            }
            let mut so = converted_layers(doc, &l.name, children)?;
            so.clipped = clipped;
            let new_id = so.id;
            // The variables of the layers that move into the contents (the converted layers and the layers inside a
            // converted group) go, with their data set values (#26715).
            let mut converted = HashSet::new();
            for id in &ids {
                if let Some(l) = doc.layer(*id) {
                    subtree_ids(l, &mut converted);
                }
            }
            // As with Group Layers, place the result in the top selected root's parent. Insert
            // before removal so paths shifting in other parents cannot discard unselected content.
            doc.insert_above(Some(top), so);
            for id in &ids {
                doc.remove(*id).ok_or(EngineError::NoLayer(*id))?;
            }
            crate::variables_cmds::drop_variables_where(doc, |d| converted.contains(&d.layer));
            new_id
        };
        *active = Some(new_id);
        Ok(new_id)
    })?;
    crate::layer_multi_cmds::reselect(s, vec![new_id], Some(new_id));
    Ok(json!({"layer": new_id.0}))
}

/// Converts the one layer `id` to a smart object where it stands, as Convert to Smart Object does for a single
/// layer, and returns the smart object's id. Also the conversion a smart filter drop onto a layer makes (#12991).
pub(crate) fn convert_layer(doc: &mut Document, id: LayerId) -> Result<LayerId> {
    let l = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    // A comp that saved a higher opacity than the layer has now could not be restored once
    // the opacity lives inside the contents, so such a layer keeps it on the smart object.
    // Dissolve was not measured and its coverage is not the same twice over (inside the
    // contents and again on the smart object): it keeps the presentation on the smart object.
    let fold = l.blend != BlendMode::Dissolve && !comp_saves_higher_opacity(doc, id, l.opacity);
    let source_opacity = if fold { l.opacity } else { 1.0 };
    let so = if fold {
        layer_to_smart_folding_presentation(doc, l)?
    } else {
        single_layer_to_smart(doc, l, false, |inner| converted_layers(doc, &l.name, vec![inner]))?
    };
    let new_id = so.id;
    doc.insert_above(Some(id), so);
    let converted = doc.remove(id).ok_or(EngineError::NoLayer(id))?;
    drop_converted_layer_variables(doc, &converted);
    retarget_layer_refs(doc, id, new_id, source_opacity);
    Ok(new_id)
}

/// The converted layer's Visibility variable stays on its smart object. Drop its other variables and all those
/// of the layers inside it, with their data set values (#26715).
pub(crate) fn drop_converted_layer_variables(doc: &mut Document, converted: &Layer) {
    let mut ids = HashSet::new();
    subtree_ids(converted, &mut ids);
    crate::variables_cmds::drop_variables_where(doc, |d| ids.contains(&d.layer) && !(d.layer == converted.id && d.kind == VarKind::Visibility));
}

/// Refuses to nest a smart object whose Edit Contents document is open: saving that document writes back into
/// the parent's instances ([`super::commit_child`]), which would then sit inside the new smart object's contents
/// and no longer be found, so the edits could only be lost.
pub(super) fn refuse_open_contents(s: &Session, ids: &[LayerId]) -> Result<()> {
    fn holds(l: &Layer, open: &[SmartContentsId]) -> bool {
        matches!(&l.content, LayerContent::Smart(sm) if open.contains(&sm.contents_id)) || l.children().is_some_and(|c| c.iter().any(|l| holds(l, open)))
    }
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let open: Vec<SmartContentsId> = s.smart_links.iter().filter(|l| l.parent == st.doc.id).map(|l| l.contents_id).collect();
    if open.is_empty() {
        return Ok(());
    }
    let roots = crate::layer_multi_cmds::top_level(&st.doc, ids);
    if roots.iter().filter_map(|id| st.doc.layer(*id)).any(|l| holds(l, &open)) { Err(other(super::SMART_CONTENTS_OPEN)) } else { Ok(()) }
}

/// Whether a layer comp (or the last document state) records `layer` with an opacity above
/// `opacity`. That includes every nonzero saved opacity of a layer at 0 %.
fn comp_saves_higher_opacity(doc: &Document, layer: LayerId, opacity: f32) -> bool {
    doc.layer_comps
        .iter()
        .chain(doc.last_document_state.as_ref())
        .any(|comp| comp.states.iter().any(|st| st.layer == layer && st.appearance.as_ref().is_some_and(|a| a.opacity > opacity + 1e-6)))
}

/// Points comps, surviving variables and slices at the smart object that replaced layer `from`.
/// When the layer's opacity moved into the contents (#18463), a comp's saved opacity is rebased
/// against it: applying the comp keeps the opacity it recorded (as far as 100 % on the smart
/// object allows) instead of multiplying it in twice.
pub(super) fn retarget_layer_refs(doc: &mut Document, from: LayerId, to: LayerId, source_opacity: f32) {
    let Some((fill_opacity, effects)) = doc.layer(to).map(|l| (l.fill_opacity, l.effects.clone())) else { return };
    for comp in doc.layer_comps.iter_mut().chain(doc.last_document_state.as_mut()) {
        for state in comp.states.iter_mut().filter(|state| state.layer == from) {
            state.layer = to;
            if let Some(appearance) = &mut state.appearance {
                appearance.opacity = if source_opacity > 0.0 { (appearance.opacity / source_opacity).min(1.0) } else { 1.0 };
                appearance.fill_opacity = fill_opacity;
                appearance.effects = effects.clone();
            }
        }
    }
    for def in doc.variables.defs.iter_mut().filter(|def| def.layer == from) {
        def.layer = to;
    }
    for slice in doc.slices.list.iter_mut().filter(|slice| slice.layer == Some(from)) {
        slice.layer = Some(to);
    }
    super::mockup::retarget_inputs(doc, from, to);
}

// ---------- contents ----------

pub(super) fn via_copy(s: &mut Session, p: &Value) -> Result<Value> {
    let id = layer_param(s, p)?;
    let mut copied = None;
    let result = s.edit("New Smart Object via Copy", |doc, active| {
        let src = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
        let mut copy = src.duplicate();
        copy.name = doc.copy_name(&src.name);
        if let LayerContent::Smart(sm) = &mut copy.content {
            // Read once: the placement is restated for the very contents the copy embeds.
            let contents = source_bytes(&doc.metadata, &sm.source);
            // The copy drops the PSD record that placed it: restate its placement in source pixels first (#10553).
            if let Some((name, bytes)) = &contents
                && let Some((m, pixels)) = super::contents::units_fit(sm, || super::rendering::read_contents_box(doc, sm, name, bytes))
            {
                super::contents::restate_units(sm, &m, pixels);
            }
            // Independent contents: resolve to embedded bytes and drop the shared PSD uuid.
            let original = sm.contents_id;
            sm.contents_id = SmartContentsId::fresh();
            if let Some((file_name, bytes)) = contents {
                copied = Some((original, sm.contents_id, bytes.clone()));
                sm.source = SmartSource::Embedded { file_name, bytes };
                sm.source_size = None;
            }
        } else {
            return Err(other("the layer is not a smart object"));
        }
        detach_psd(&mut copy);
        let new_id = doc.insert_above(Some(id), copy);
        *active = Some(new_id);
        Ok(json!({"layer": new_id.0}))
    })?;
    // The copy's contents came from the same file: Edit Contents resolves their relative links there too (#12239).
    if let (Some((original, fresh, bytes)), Some(parent)) = (copied, s.active().map(|d| d.doc.id))
        && let Some(origin) = s.smart_origin(parent, original, &bytes)
    {
        s.note_smart_origin(parent, fresh, origin, &bytes);
    }
    Ok(result)
}

#[cfg(test)]
#[path = "reset_transform_history_name_tests.rs"]
mod reset_transform_history_name_tests;

#[cfg(test)]
#[path = "convert_adjustment_tests.rs"]
mod convert_adjustment_tests;
