use super::*;
use photocraft_doc::Document;

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn layer(s: &Session, id: u64) -> &Layer {
    doc(s).layer(LayerId(id)).unwrap()
}

fn composite(s: &Session) -> photocraft_compose::Buffer {
    let d = doc(s);
    photocraft_compose::render(d, d.bounds())
}

fn max_diff(a: &photocraft_compose::Buffer, b: &photocraft_compose::Buffer) -> f32 {
    a.px.iter().zip(&b.px).flat_map(|(p, q)| p.iter().zip(q).map(|(x, y)| (x - y).abs())).fold(0.0, f32::max)
}

/// The quantisation step of one stored sample: the baked layer is stored at the document's depth.
fn tolerance(depth: u32) -> f32 {
    match depth {
        8 => 2.5 / 255.0,
        16 => 2.0 / 32768.0 + 1e-4,
        _ => 1e-4,
    }
}

/// Sets the pixels of `area` on the active layer to `hex`, through the document (the state
/// `edit.fill` leaves).
fn fill_active(s: &mut Session, area: photocraft_geom::Rect, hex: &str) {
    let rgba = crate::commands::parse_hex(hex).unwrap();
    s.edit("setup", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let px = photocraft_raster::from_rgba(&surf.format(), rgba);
        let data: Vec<f32> = (0..(area.width() * area.height()) as usize).flat_map(|_| px.iter().copied()).collect();
        surf.write_region(area, &data);
        Ok(())
    })
    .unwrap();
}

/// A white Background and a red rectangle (partly off the right edge of the canvas) with a
/// Normal-mode drop shadow, outer glow, inner shadow, outside stroke and a half colour overlay.
fn scene(depth: u32) -> (Session, u64) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48, "depth": depth})).unwrap();
    let id = s.execute("layer.new.layer", json!({"name": "a"})).unwrap()["layer"].as_u64().unwrap();
    fill_active(&mut s, photocraft_geom::Rect::new(14, 10, 64, 30), "#e02010");
    s.execute("layer.layerStyle.dropShadow", json!({"blend": "normal", "distance": 6, "size": 4, "color": "#102040"})).unwrap();
    s.execute("layer.layerStyle.outerGlow", json!({"blend": "normal", "size": 5, "color": "#20c040", "add": true})).unwrap();
    s.execute("layer.layerStyle.innerShadow", json!({"blend": "normal", "distance": 3, "size": 3, "add": true})).unwrap();
    s.execute("layer.layerStyle.stroke", json!({"size": 2, "position": "outside", "color": "#0000ff", "add": true})).unwrap();
    s.execute("layer.layerStyle.colorOverlay", json!({"color": "#ffff00", "opacity": 50, "add": true})).unwrap();
    (s, id)
}

fn bake_and_check(s: &mut Session, id: u64, depth: u32) {
    let before = composite(s);
    let steps = s.active().unwrap().history.past_len();
    let r = s.execute(ID, json!({})).unwrap();
    assert_eq!(r["layers"], json!([id]));
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "one history step");
    let l = layer(s, id);
    assert!(l.effects.items.is_empty(), "effects baked");
    assert!(matches!(l.content, LayerContent::Raster(_)));
    assert!(l.mask.is_none() && l.vector_mask.is_none(), "masks applied");
    assert_eq!(l.fill_opacity, 1.0);
    let after = composite(s);
    let d = max_diff(&before, &after);
    assert!(d <= tolerance(depth), "depth {depth}: composite changed by {d}");
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(layer(s, id).effects.items.len(), 5, "undo restores the effects");
    assert_eq!(max_diff(&before, &composite(s)), 0.0, "undo restores the picture");
}

#[test]
fn bakes_effects_without_changing_the_composite() {
    for depth in [8, 16, 32] {
        let (mut s, id) = scene(depth);
        bake_and_check(&mut s, id, depth);
    }
}

#[test]
fn fill_opacity_masks_and_layer_opacity_go_into_the_pixels() {
    for depth in [8, 16, 32] {
        let (mut s, id) = scene(depth);
        s.execute("layer.setProps", json!({"layer": id, "fill": 0.4, "opacity": 0.7})).unwrap();
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 34, "height": 48})).unwrap();
        s.execute("layer.layerMask.revealSelection", json!({})).unwrap();
        let square = json!({"subpaths": [{"closed": true, "knots": [[4, 4], [60, 4], [60, 26], [4, 26]]}]});
        s.execute("layer.vectorMask.add", json!({"layer": id, "path": square})).unwrap();
        bake_and_check(&mut s, id, depth);
        s.execute("edit.redo", json!({})).unwrap();
        assert_eq!(layer(&s, id).opacity, 1.0, "the layer's own opacity is in the pixels");
    }
}

#[test]
fn keeps_the_pixels_past_the_canvas() {
    let (mut s, id) = scene(8);
    s.execute(ID, json!({"layer": id})).unwrap();
    let LayerContent::Raster(px) = &layer(&s, id).content else { panic!() };
    // The rectangle runs to x = 70 and its stroke and glow further, past the 64 px canvas.
    assert!(px.content_bounds().x1 > 70, "{:?}", px.content_bounds());
}

#[test]
fn rasterizes_fill_content_first() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30})).unwrap();
    s.execute("layer.newFillLayer.solidColor", json!({"color": "#3366cc"})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap().0;
    let square = json!({"subpaths": [{"closed": true, "knots": [[8, 8], [28, 8], [28, 20], [8, 20]]}]});
    s.execute("layer.vectorMask.add", json!({"layer": id, "path": square})).unwrap();
    s.execute("layer.layerStyle.stroke", json!({"size": 3, "position": "outside", "color": "#ff0000"})).unwrap();
    let before = composite(&s);
    let steps = s.active().unwrap().history.past_len();
    s.execute(ID, json!({})).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "rasterize and bake are one step");
    assert!(matches!(layer(&s, id).content, LayerContent::Raster(_)));
    assert!(layer(&s, id).effects.items.is_empty());
    assert!(max_diff(&before, &composite(&s)) <= tolerance(8));
}

#[test]
fn rasterize_layer_turns_a_vector_mask_into_a_pixel_mask_and_keeps_effects() {
    let (mut s, id) = scene(8);
    // Effects alone: Rasterize › Layer has nothing to do (Rasterize › Layer Style bakes them).
    assert!(s.execute("layer.rasterize.layer", json!({})).is_err());
    let square = json!({"subpaths": [{"closed": true, "knots": [[4, 4], [40, 4], [40, 40], [4, 40]]}]});
    s.execute("layer.vectorMask.add", json!({"layer": id, "path": square})).unwrap();
    let before = composite(&s);
    s.execute("layer.rasterize.layer", json!({})).unwrap();
    let l = layer(&s, id);
    assert!(l.vector_mask.is_none() && l.mask.is_some(), "vector mask became a pixel mask");
    assert_eq!(l.effects.items.len(), 5, "effects stay live");
    assert!(max_diff(&before, &composite(&s)) <= tolerance(8));
}

#[test]
fn disabled_and_bad_params_fail_gracefully() {
    let mut empty = crate::session();
    assert!(empty.execute(ID, json!({})).is_err(), "no document");
    let (mut s, id) = scene(8);
    let bg = doc(&s).layers[0].id.0;
    assert!(s.execute(ID, json!({"layer": bg})).is_err(), "the Background has no effects");
    assert!(s.execute(ID, json!({"layer": u64::MAX})).is_err(), "no such layer");
    assert!(s.execute(ID, json!({"layer": u64::MAX})).is_err(), "no such layer");
    assert_eq!(layer(&s, id).effects.items.len(), 5, "a bad call changes nothing");
    s.execute("layer.layerStyle.hideAllEffects", json!({})).unwrap();
    assert!(s.execute(ID, json!({"layer": id})).is_err(), "hidden effects: nothing to bake");
    s.execute("layer.layerStyle.showAllEffects", json!({})).unwrap();
    let g = s.execute("layer.new.group", json!({})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.layerStyle.stroke", json!({"layer": g})).unwrap();
    assert!(s.execute(ID, json!({"layer": g})).is_err(), "group styles are not baked");
}

/// #4974: a layer that fails to bake takes back the ones baked before it.
#[test]
fn a_later_layer_failing_takes_back_the_baked_ones() {
    let (mut s, id) = scene(8);
    let st = s.active_mut().unwrap();
    st.saved_revision = st.revision;
    let before = s.active().unwrap().doc.clone();
    let steps = s.active().unwrap().history.past_len();
    let journal = s.journal.len();
    let calls = std::cell::Cell::new(0);
    let r = bake_layers(&mut s, vec![LayerId(id), LayerId(id)], |s, id, key| {
        calls.set(calls.get() + 1);
        if calls.get() == 1 { bake_one(s, id, key) } else { Err(EngineError::Other("second layer failed".into())) }
    });
    assert!(r.is_err());
    assert_eq!(calls.get(), 2);
    assert_eq!(layer(&s, id).effects.items.len(), 5);
    assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &before));
    assert_eq!(s.active().unwrap().history.past_len(), steps);
    assert!(!s.active().unwrap().history.can_redo());
    assert_eq!(s.journal.len(), journal);
    assert!(!s.active().unwrap().is_dirty());
}

/// A layer with no effects is refused before a step starts: the revision does not move.
#[test]
fn a_layer_without_effects_changes_nothing() {
    let (mut s, _) = scene(8);
    let plain = s.execute("layer.new.layer", json!({"name": "plain"})).unwrap()["layer"].as_u64().unwrap();
    let st = s.active_mut().unwrap();
    st.saved_revision = st.revision;
    let (revision, steps) = (s.active().unwrap().revision, s.active().unwrap().history.past_len());
    let err = bake_layers(&mut s, vec![LayerId(plain)], bake_one).unwrap_err().to_string();
    assert!(err.contains("no layer effects"), "{err}");
    assert_eq!(s.active().unwrap().revision, revision);
    assert_eq!(s.active().unwrap().history.past_len(), steps);
    assert!(!s.active().unwrap().is_dirty());
}

/// Through the command itself: a layer without effects is refused and nothing moves.
#[test]
fn rasterize_layer_style_on_a_layer_without_effects_changes_nothing() {
    let (mut s, _) = scene(8);
    s.execute("layer.new.layer", json!({"name": "plain"})).unwrap();
    let st = s.active_mut().unwrap();
    st.saved_revision = st.revision;
    let (revision, steps, journal) = (s.active().unwrap().revision, s.active().unwrap().history.past_len(), s.journal.len());
    let err = s.execute(ID, json!({})).unwrap_err().to_string();
    assert!(err.contains("no selected layer has layer effects"), "{err}");
    assert_eq!(s.active().unwrap().revision, revision);
    assert_eq!(s.active().unwrap().history.past_len(), steps);
    assert_eq!(s.journal.len(), journal);
    assert!(!s.active().unwrap().is_dirty());
}

#[test]
fn bake_plan_covers_the_large_sizes_without_a_full_canvas() {
    for area in [photocraft_geom::Rect::new(0, 0, 17000, 17000), photocraft_geom::Rect::new(0, 0, 40000, 30000)] {
        let plan = bake_plan(area);
        assert!(plan.len() > 1, "the bake is split for {area:?}");
        assert_eq!(plan.first().unwrap().x0, area.x0);
        assert_eq!(plan.last().unwrap().x1, area.x1);
        let mut covered = 0u64;
        for (i, band) in plan.iter().enumerate() {
            assert_eq!(band.x0, area.x0);
            assert_eq!(band.x1, area.x1);
            if i > 0 {
                assert_eq!(band.y0, plan[i - 1].y1, "bands are contiguous and disjoint");
            }
            let px = u64::from(band.width()) * u64::from(band.height());
            assert!(px <= BAKE_BAND_CAP_PIXELS, "one band holds {px} px");
            covered += px;
        }
        assert_eq!(covered, u64::from(area.width()) * u64::from(area.height()), "every pixel is planned once");
    }
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "depth": 8})).unwrap();
    let fmt = doc(&s).pixel_format();
    // 40000 x 30000 at 8-bit needs ~4.9 GB of output tiles: within the 64-bit
    // MAX_LAYER_BYTES (32 GB) but past the 32-bit limit (2 GB), so the plan is admitted
    // only on 64-bit targets.
    if cfg!(target_pointer_width = "64") {
        assert!(check_bake_plan(photocraft_geom::Rect::new(0, 0, 40000, 30000), fmt).is_ok());
    } else {
        assert!(check_bake_plan(photocraft_geom::Rect::new(0, 0, 40000, 30000), fmt).is_err());
    }
    assert!(check_bake_plan(photocraft_geom::Rect::new(0, 0, 17000, 17000), fmt).is_ok());
    assert!(check_bake_plan(photocraft_geom::Rect::new(0, 0, 300000, 300000), fmt).is_err());
    // A 1,000,000-wide band is one 256-row tile band of 256M px: past the per-band cap.
    assert!(check_bake_plan(photocraft_geom::Rect::new(0, 0, 1_000_000, 256), fmt).is_err());
}

#[test]
fn banded_bake_matches_the_single_render_at_every_seam() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 80, "height": 600, "depth": 8})).unwrap();
    let id = s.execute("layer.new.layer", json!({"name": "a"})).unwrap()["layer"].as_u64().unwrap();
    fill_active(&mut s, photocraft_geom::Rect::new(10, 10, 80, 590), "#e02010");
    s.execute("layer.layerStyle.dropShadow", json!({"blend": "normal", "distance": 6, "size": 4, "color": "#102040"})).unwrap();
    s.execute("layer.layerStyle.outerGlow", json!({"blend": "normal", "size": 5, "color": "#20c040", "add": true})).unwrap();
    s.execute("layer.layerStyle.stroke", json!({"size": 2, "position": "outside", "color": "#0000ff", "add": true})).unwrap();
    let l = layer(&s, id).clone();
    let area = render_area(doc(&s), &l);
    let fmt = doc(&s).pixel_format();
    let n = fmt.channels();
    let mut one_shot_doc = doc(&s).clone();
    let stack = std::mem::replace(&mut one_shot_doc.layers, vec![alone_layer(&l)].into());
    let buf = photocraft_compose::render(&one_shot_doc, area);
    one_shot_doc.layers = stack;
    let mut expected = Surface::new(fmt);
    let mut data = vec![0.0f32; buf.px.len() * n];
    for (px, out) in buf.px.iter().zip(data.chunks_exact_mut(n)) {
        from_rgba_into(&fmt, *px, out);
    }
    expected.write_region(buf.rect, &data);
    let expected = expected.read_region(area);
    for band_rows in [256, 512] {
        let mut d = doc(&s).clone();
        let banded = bake_surface(&mut d, area, alone_layer(&l), fmt, band_rows).unwrap();
        assert_eq!(banded.read_region(area), expected, "band_rows {band_rows}: pixels differ from the single render");
    }
}

#[test]
fn bake_surface_restores_the_layer_stack() {
    let (mut s, id) = scene(8);
    let l = layer(&s, id).clone();
    let area = render_area(doc(&s), &l);
    let fmt = doc(&s).pixel_format();
    let mut d = doc(&s).clone();
    let layers_before = d.layers.clone();
    let px = bake_surface(&mut d, area, alone_layer(&l), fmt, 256).unwrap();
    assert!(!px.content_bounds().is_empty(), "the banded bake produced pixels");
    assert_eq!(d.layers, layers_before, "the real stack is restored after the banded render");
}

#[test]
fn a_bake_refused_by_the_plan_changes_nothing() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300000, "height": 300000, "background": "transparent"})).unwrap();
    let id = s.execute("layer.new.layer", json!({"name": "big"})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.layerStyle.dropShadow", json!({"layer": id})).unwrap();
    s.execute("layer.layerStyle.blendingOptions", json!({"layer": id, "transparencyShapesLayer": false})).unwrap();
    s.execute("select.rect", json!({"x": 1, "y": 2, "width": 3, "height": 4})).unwrap();
    let st = s.active_mut().unwrap();
    st.saved_revision = st.revision;
    let (revision, steps, journal) = (s.active().unwrap().revision, s.active().unwrap().history.past_len(), s.journal.len());
    let selection = s.active().unwrap().doc.selection.clone();
    let before = s.active().unwrap().doc.clone();
    let err = s.execute(ID, json!({"layer": id})).unwrap_err().to_string();
    assert!(err.contains("Rasterize Layer Style"), "{err}");
    assert!(!err.contains("internal error"), "{err}");
    assert_eq!(layer(&s, id).effects.items.len(), 1, "the effect stays live");
    assert!(matches!(layer(&s, id).content, LayerContent::Raster(_)), "the raster stays");
    // The refusal happens inside `compound`, whose checkpoint restore bumps the revision by
    // exactly one (view bookkeeping) and follows it with `saved_revision` for a clean document:
    // the actual document, history, journal and selection are the ones from before the call.
    assert_eq!(s.active().unwrap().revision, revision + 1, "one checkpoint-restore revision bump");
    assert_eq!(s.active().unwrap().saved_revision, s.active().unwrap().revision, "the clean document stays clean");
    assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &before), "the document itself was restored");
    assert_eq!(s.active().unwrap().history.past_len(), steps);
    assert_eq!(s.journal.len(), journal);
    assert_eq!(s.active().unwrap().doc.selection, selection);
    assert!(!s.active().unwrap().is_dirty());
    // Control: a refusal before `compound` starts (no effects) moves no revision at all.
    let plain = s.execute("layer.new.layer", json!({"name": "plain"})).unwrap()["layer"].as_u64().unwrap();
    let revision = s.active().unwrap().revision;
    assert!(s.execute(ID, json!({"layer": plain})).is_err());
    assert_eq!(s.active().unwrap().revision, revision, "a pre-compound refusal bumps no revision");
}

#[test]
fn layer_style_on_a_huge_fill_document_is_refused_before_rasterizing() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40000, "height": 30000, "background": "transparent"})).unwrap();
    let id = s.execute("layer.newFillLayer.solidColor", json!({"color": "#3366cc"})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.layerStyle.dropShadow", json!({"layer": id})).unwrap();
    let st = s.active_mut().unwrap();
    st.saved_revision = st.revision;
    let steps = s.active().unwrap().history.past_len();
    let err = s.execute(ID, json!({"layer": id})).unwrap_err().to_string();
    assert!(err.contains("Rasterize Layer Style"), "{err}");
    assert!(err.contains("working memory"), "{err}");
    assert!(!err.contains("internal error"), "{err}");
    assert!(matches!(layer(&s, id).content, photocraft_doc::LayerContent::Fill(_)), "the fill layer stays live");
    assert_eq!(layer(&s, id).effects.items.len(), 1, "the effect stays live");
    assert_eq!(s.active().unwrap().history.past_len(), steps, "no history step");
    assert!(!s.active().unwrap().is_dirty(), "document remains clean");
}

#[test]
fn layer_style_on_a_shape_far_larger_than_the_canvas_still_bakes() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 400, "depth": 8})).unwrap();
    // The shape path reaches far past the canvas; its pixels are clipped to the canvas.
    let id = s.execute("shape.create", json!({"kind": "rect", "rect": [0, 0, 40000, 40000], "fill": "#e02010"})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.layerStyle.dropShadow", json!({"layer": id})).unwrap();
    s.execute(ID, json!({"layer": id})).unwrap();
    assert!(matches!(layer(&s, id).content, LayerContent::Raster(_)), "the shape is baked to pixels");
    assert!(layer(&s, id).effects.items.is_empty(), "the effect is baked in");
}

#[test]
fn layer_style_guard_stops_at_the_compositor_render_cap() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "depth": 8})).unwrap();
    let fmt = doc(&s).pixel_format();
    // 32768 x 32768 px is MAX_RENDER_PIXELS (2^30), the largest area `render` fills.
    assert_eq!(u64::from(32768u32) * u64::from(32768u32), photocraft_compose::MAX_RENDER_PIXELS);
    let cap = photocraft_geom::Rect::new(0, 0, 32768, 32768);
    let over = photocraft_geom::Rect::new(0, 0, 32768, 32769);
    // On 32-bit targets one render buffer at the cap is past what can be allocated, so it is refused.
    if cfg!(target_pointer_width = "64") {
        assert!(check_render_area(cap, fmt).is_ok());
    } else {
        assert!(check_render_area(cap, fmt).is_err(), "a buffer at the cap cannot be allocated on 32-bit");
    }
    let err = check_render_area(over, fmt).unwrap_err().to_string();
    assert!(err.contains("Rasterize Layer Style"), "{err}");
    assert!(err.contains("working memory"), "{err}");
    // A 20000 x 20000 document is past the old 8 GiB dense budget but under the cap; on 32-bit
    // targets its render buffer alone is too large to allocate.
    let big = photocraft_geom::Rect::new(0, 0, 20000, 20000);
    if cfg!(target_pointer_width = "64") {
        assert!(check_render_area(big, fmt).is_ok());
    } else {
        assert!(check_render_area(big, fmt).is_err(), "one buffer past isize::MAX bytes cannot be allocated on 32-bit");
    }
    // 9000 x 9000 px keeps each buffer below one allocation's limit even on 32-bit targets.
    assert!(check_render_area(photocraft_geom::Rect::new(0, 0, 9000, 9000), fmt).is_ok());
}
