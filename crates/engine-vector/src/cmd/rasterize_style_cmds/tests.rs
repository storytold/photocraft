use super::*;
use photocraft_color::PixelFormat;
use photocraft_doc::{Document, Effect, FxCommon, Pattern};
use photocraft_geom::Rect;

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
fn fill_opacity_masks_and_layer_opacity_survive_the_bake() {
    for depth in [8, 16, 32] {
        let (mut s, id) = scene(depth);
        s.execute("layer.setProps", json!({"layer": id, "fill": 0.4, "opacity": 0.7})).unwrap();
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 34, "height": 48})).unwrap();
        s.execute("layer.layerMask.revealSelection", json!({})).unwrap();
        let square = json!({"subpaths": [{"closed": true, "knots": [[4, 4], [60, 4], [60, 26], [4, 26]]}]});
        s.execute("layer.vectorMask.add", json!({"layer": id, "path": square})).unwrap();
        bake_and_check(&mut s, id, depth);
        s.execute("edit.redo", json!({})).unwrap();
        assert_eq!(layer(&s, id).opacity, 0.7, "the layer's own opacity stays a property");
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

// #14960 pattern-overlay origin test, moved here: Rasterize > Layer Style is a vector command
// (engine-vector registers `layer.rasterize.layerStyle`), and engine-core's test process
// installs only core commands, so the bake could not run there. Assertions unchanged.

/// The measured 20 x 20 pattern of #14960: quadrants red / green / blue / black, and one white
/// marker pixel at tile (0, 0).
fn quad_pattern() -> Pattern {
    let mut tile = Surface::new(PixelFormat::RGBA8);
    tile.fill_rect(Rect::new(0, 0, 10, 10), &[1.0, 0.0, 0.0, 1.0]);
    tile.fill_rect(Rect::new(10, 0, 20, 10), &[0.0, 1.0, 0.0, 1.0]);
    tile.fill_rect(Rect::new(0, 10, 10, 20), &[0.0, 0.0, 1.0, 1.0]);
    tile.fill_rect(Rect::new(10, 10, 20, 20), &[0.0, 0.0, 0.0, 1.0]);
    tile.fill_rect(Rect::new(0, 0, 1, 1), &[1.0, 1.0, 1.0, 1.0]);
    Pattern::new("quadrants", tile, 20, 20)
}

/// A linked Pattern Overlay with the measured defaults: Normal, 100 %, scale 100, angle 0,
/// Link with Layer on, phase 0 / 0.
fn linked_overlay() -> Effect {
    Effect::PatternOverlay {
        common: FxCommon::new(BlendMode::Normal, 1.0),
        name: "quadrants".into(),
        id: String::new(),
        scale: 1.0,
        angle: 0.0,
        link: true,
        phase: (0.0, 0.0),
    }
}

/// A raster layer holding a filled rectangle at `rect`, as the measured "Shape" layer.
fn shape(rect: Rect) -> LayerContent {
    let mut s = Surface::new(PixelFormat::RGBA8);
    s.fill_rect(rect, &[1.0, 0.5, 0.0, 1.0]);
    LayerContent::Raster(s)
}

/// The move phase `id` carries in `doc` (`Effects::move_phase`).
fn phase(doc: &Document, id: LayerId) -> Option<(f64, f64)> {
    doc.layer(id).expect("the layer is there").effects.move_phase
}

/// The open document.
fn open_doc(s: &Session) -> &Document {
    &s.active().expect("a document is open").doc
}

/// The flattened `rect` as one letter per pixel, row-major (W white, R red, G green, B blue,
/// K black, `?` for anything else).
fn letters(doc: &Document, rect: Rect) -> Vec<char> {
    let q = |v: f32| v > 0.5;
    photocraft_compose::render(doc, rect)
        .px
        .iter()
        .map(|p| match (q(p[0]), q(p[1]), q(p[2])) {
            (true, false, false) => 'R',
            (false, true, false) => 'G',
            (false, false, true) => 'B',
            (false, false, false) => 'K',
            (true, true, true) => 'W',
            _ => '?',
        })
        .collect()
}

/// A session on an 80 x 80 RGB8 document with the #14960 pattern registered and `layer` above
/// the Background, and that layer's id.
fn pattern_session(layer: Layer) -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 80, "height": 80, "depth": 8, "mode": "rgb", "background": "transparent"})).expect("a document opens");
    let id = layer.id;
    s.edit("setup", |doc, _| {
        doc.patterns.push(quad_pattern());
        doc.layers.push(layer);
        Ok(())
    })
    .expect("the layer is set up");
    (s, id)
}

/// Not measured by #14960, pinned as it now is: Rasterize > Layer Style bakes the style and
/// clears the recorded phase together with the reference point, so an overlay added after that
/// bake tiles from the document origin even though the layer physically moved +5,+3. The
/// issue's "an overlay added after a move tiles from that move" rule does not reach the state a
/// bake leaves behind, and this test pins that limit instead of guessing a rule for it.
#[test]
fn a_new_overlay_after_a_style_bake_starts_at_the_document_origin() {
    let mut l = Layer::new("Shape", shape(Rect::new(20, 16, 40, 36)));
    l.effects.items = vec![linked_overlay()];
    let (mut s, id) = pattern_session(l);
    s.execute("layer.translate", json!({"layer": id.0, "dx": 5, "dy": 3})).expect("the layer moves");
    assert_eq!(phase(open_doc(&s), id), Some((5.0, 3.0)), "the move records the phase the overlay reads");
    // 5 px inside the moved shape: on the grid that starts at (5, 3) the tile is (25, 26) -> red.
    assert_eq!(letters(open_doc(&s), Rect::new(30, 29, 31, 30)), vec!['R'], "the overlay the bake bakes in follows the phase");
    s.execute(ID, json!({"layer": id.0})).expect("the style bakes");
    assert_eq!(phase(open_doc(&s), id), None, "the bake clears the phase with the style");
    s.edit("a new overlay", |doc, _| {
        doc.layer_mut(id).expect("the layer").effects.items = vec![linked_overlay()];
        Ok(())
    })
    .expect("the new overlay lands");
    assert_eq!(
        letters(open_doc(&s), Rect::new(30, 29, 31, 30)),
        vec!['G'],
        "the new overlay starts on the document grid, not on the phase the moved layer carried"
    );
}
