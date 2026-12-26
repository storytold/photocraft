//! #10868, #28485: crop fill synthesises an editable active raster from its own pixels and leaves the
//! Background below it in the background colour.

use photocraft_doc::{Document, Layer, LayerContent, LayerId, TextLayer};
use photocraft_engine::Session;
use photocraft_geom::Rect;
use serde_json::{Value, json};

const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const GREEN: [f32; 4] = [0.0, 1.0, 0.0, 1.0];
const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const MAGENTA: [f32; 4] = [1.0, 0.0, 1.0, 1.0];
const YELLOW: [f32; 4] = [1.0, 1.0, 0.0, 1.0];

struct Layers {
    background: LayerId,
    quads: LayerId,
    small: LayerId,
    edge: LayerId,
    hidden: LayerId,
    text: LayerId,
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn raster(d: &Document, name: &str, bounds: Rect, color: [f32; 4]) -> Layer {
    let fmt = d.pixel_format();
    let mut layer = Layer::raster(name, fmt);
    layer.surface_mut().unwrap().fill_rect(bounds, &photocraft_raster::from_rgba(&fmt, color));
    layer
}

/// The scene is the measured 800 × 500 one at half size: the fills' cost grows with the canvas, and
/// turned controls must fit under the 1 MiB transform limit that the preference test can set
/// process-wide.
const DIVISOR: i32 = 2;

/// The measured scene, with a deliberately different crop extension colour.
fn scene() -> (Session, Layers) {
    let divisor = DIVISOR;
    let rect = |x0, y0, x1, y1| Rect::new(x0 / divisor, y0 / divisor, x1 / divisor, y1 / divisor);
    let mut s = Session::new();
    s.execute("file.new", json!({"width":800/divisor,"height":500/divisor,"depth":8,"background":"white"})).unwrap();
    s.execute("tools.setColors", json!({"background":"#ff00ff"})).unwrap();
    let ids = s
        .edit("Fixture", |d, _| {
            let background = d.background().unwrap().id;
            let mut quads = raster(d, "Quads", rect(0, 0, 800, 500), RED);
            let fmt = d.pixel_format();
            let surf = quads.surface_mut().unwrap();
            for (bounds, color) in [(rect(400, 0, 800, 250), GREEN), (rect(0, 250, 400, 500), BLUE), (rect(400, 250, 800, 500), YELLOW)] {
                surf.fill_rect(bounds, &photocraft_raster::from_rgba(&fmt, color));
            }
            let small = raster(d, "Small", rect(350, 200, 450, 300), RED);
            let edge = raster(d, "EdgeHalf", rect(600, 0, 800, 250), BLUE);
            let mut hidden = raster(d, "Hidden", rect(0, 0, 800, 500), RED);
            hidden.visible = false;
            let text = Layer::new("T", LayerContent::Text(TextLayer { text: "T".into(), ..Default::default() }));
            let ids = Layers { background, quads: quads.id, small: small.id, edge: edge.id, hidden: hidden.id, text: text.id };
            d.layers.extend([quads, small, edge, hidden, text]);
            Ok(ids)
        })
        .unwrap();
    (s, ids)
}

fn select(s: &mut Session, id: LayerId) {
    s.execute("layer.select", json!({"layer":id.0})).unwrap();
}

/// Extends the frame to the right by one eighth of the original width.
fn frame(turned: bool) -> Value {
    let divisor = DIVISOR;
    json!({"x":0,"y":0,"width":900/divisor,"height":500/divisor,"angle":if turned { 10 } else { 0 },"deleteCroppedPixels":true})
}

/// Samples the same relative point inside the new strip in both fixture sizes.
fn extension_sample() -> (i32, i32) {
    (850 / DIVISOR, 400 / DIVISOR)
}

fn crop(s: &mut Session, mut p: Value, aware: bool) {
    p["contentAware"] = json!(aware);
    s.execute("image.crop", p).unwrap();
}

fn plain_control(s: &mut Session, p: &Value) -> Document {
    crop(s, p.clone(), false);
    let plain = doc(s).clone();
    s.execute("edit.undo", json!({})).unwrap();
    plain
}

/// Checks donor colour with room for the resampling and synthesis tolerance.
fn pixel(d: &Document, id: LayerId, x: i32, y: i32, want: [f32; 4]) {
    let actual = d.layer(id).unwrap().surface().unwrap().rgba(x, y);
    assert!(actual.iter().zip(want).all(|(a, b)| (a - b).abs() < 0.06), "layer {id:?} at ({x},{y}): {actual:?}, expected {want:?}");
}

/// Compares complete layers with plain crop, including any legitimate turn or clipping.
fn unchanged(d: &Document, plain: &Document, ids: &[LayerId]) {
    for id in ids {
        // Includes bounds, pixels and metadata; turned crops legitimately transform these layers.
        assert_eq!(d.layer(*id), plain.layer(*id), "non-target {id:?} differs from plain crop");
    }
}

/// Every pixel of `id` inside `area` (the old canvas) is the plain crop's.
fn covered_as_plain(d: &Document, plain: &Document, id: LayerId, area: Rect) {
    let (got, want) = (d.layer(id).unwrap().surface().unwrap(), plain.layer(id).unwrap().surface().unwrap());
    for y in (area.y0..area.y1).step_by(7) {
        for x in (area.x0..area.x1).step_by(7) {
            assert_eq!(got.rgba(x, y), want.rgba(x, y), "layer {id:?} at ({x},{y}) differs from the plain crop");
        }
    }
}

fn named_one_step(s: &Session, past: usize, name: &str) {
    let st = s.active().unwrap();
    assert_eq!(st.history.past_len(), past + 1);
    assert_eq!(st.history.undo_label(), Some(name));
}

fn undo_redo(s: &mut Session, before: &Document) {
    let after = doc(s).clone();
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(doc(s), before);
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(doc(s), &after);
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Content-aware Crop"));
}

enum StraightCropCase {
    Quadrants,
    EdgeRaster,
    UnlockedBackground,
}

#[test]
fn straight_crop_fills_the_active_quadrant_layer_over_a_background_colour_strip() {
    check_straight_crop(StraightCropCase::Quadrants);
}

#[test]
fn straight_crop_fills_the_active_edge_layer_over_a_background_colour_strip() {
    check_straight_crop(StraightCropCase::EdgeRaster);
}

#[test]
fn straight_crop_leaves_unlocked_background_pixels_like_plain_crop() {
    check_straight_crop(StraightCropCase::UnlockedBackground);
}

/// Checks a measured straight crop at half the measured size.
fn check_straight_crop(case: StraightCropCase) {
    let (mut s, ids) = scene();
    let edge_raster = matches!(case, StraightCropCase::EdgeRaster);
    let unlocked_background = matches!(case, StraightCropCase::UnlockedBackground);
    let active = if edge_raster { ids.edge } else { ids.quads };
    if unlocked_background {
        s.edit("Layer 0", |d, _| {
            let bg = d.layer_mut(ids.background).unwrap();
            bg.name = "Layer 0".into();
            bg.locks = Default::default();
            Ok(())
        })
        .unwrap();
    }
    select(&mut s, active);
    let before = doc(&s).clone();
    let p = frame(false);
    let plain = plain_control(&mut s, &p);
    let past = s.active().unwrap().history.past_len();
    crop(&mut s, p, true);
    let d = doc(&s);
    assert_eq!((d.size.width, d.size.height), (900 / DIVISOR as u32, 500 / DIVISOR as u32));
    let mut untouched = vec![ids.background, ids.small, ids.hidden, ids.text];
    untouched.push(if edge_raster { ids.quads } else { ids.edge });
    if unlocked_background {
        assert!(d.background().is_none());
    } else {
        assert_eq!(d.layer(ids.background).unwrap().surface().unwrap().content_bounds(), Rect::new(0, 0, 900 / DIVISOR, 500 / DIVISOR));
        pixel(d, ids.background, 850 / DIVISOR, 400 / DIVISOR, MAGENTA);
    }
    let bounds = if edge_raster { Rect::new(600 / DIVISOR, 0, 900 / DIVISOR, 500 / DIVISOR) } else { Rect::new(0, 0, 900 / DIVISOR, 500 / DIVISOR) };
    assert_eq!(d.layer(active).unwrap().surface().unwrap().content_bounds(), bounds);
    pixel(d, active, 850 / DIVISOR, if edge_raster { 400 / DIVISOR } else { 125 / DIVISOR }, if edge_raster { BLUE } else { GREEN });
    // The fill adds pixels only where the crop uncovered the canvas: the active layer's own
    // pixels inside the old canvas are the plain crop's.
    covered_as_plain(d, &plain, active, Rect::new(0, 0, 800 / DIVISOR, 500 / DIVISOR));
    unchanged(d, &plain, &untouched);
    named_one_step(&s, past, "Content-aware Crop");
    undo_redo(&mut s, &before);
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(doc(&s), &before);
}

/// Checks own-layer donors and exact non-target parity after rotation.
#[test]
fn turned_rows_sample_the_active_layer_and_leave_other_layers_at_plain_crop() {
    let (x, y) = extension_sample();
    let (mut s, ids) = scene();
    let original = doc(&s).clone();
    for row in 0..3 {
        // Uniform donors isolate target selection from the existing turned-fill sampling policy.
        s.edit("Uniform Quads", |d, _| {
            let fmt = d.pixel_format();
            let bounds = d.bounds();
            d.layer_mut(ids.quads).unwrap().surface_mut().unwrap().fill_rect(bounds, &photocraft_raster::from_rgba(&fmt, GREEN));
            if row == 2 {
                d.layer_mut(ids.background).unwrap().locks = Default::default();
            }
            Ok(())
        })
        .unwrap();
        let active = if row == 1 { ids.edge } else { ids.quads };
        select(&mut s, active);
        let before = doc(&s).clone();
        let p = frame(true);
        let plain = plain_control(&mut s, &p);
        let past = s.active().unwrap().history.past_len();
        let mut p = p;
        p["contentAware"] = json!(true);
        s.execute("image.crop", p).unwrap_or_else(|error| panic!("turned row {row}, active {active:?}: {error}"));
        let d = doc(&s);
        pixel(d, active, x, y, if row == 1 { BLUE } else { GREEN });
        assert!(d.layer(active).unwrap().surface().unwrap().content_bounds().contains(x, y));
        let untouched = [ids.background, ids.small, ids.hidden, ids.text, if row == 1 { ids.quads } else { ids.edge }];
        if row != 2 {
            pixel(d, ids.background, x, y, MAGENTA);
        }
        unchanged(d, &plain, &untouched);
        named_one_step(&s, past, "Content-aware Crop");
        undo_redo(&mut s, &before);
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(doc(&s), &before);
        s.execute("edit.undo", json!({})).unwrap(); // Restore the scene before the uniform edit.
        assert_eq!(doc(&s), &original);
    }
}

/// Selecting the Background leaves each other layer identical to its plain crop.
#[test]
fn background_active_takes_the_fill_alone() {
    let (mut s, ids) = scene();
    let original = doc(&s).clone();
    for turned in [false, true] {
        let (x, y) = extension_sample();
        select(&mut s, ids.background);
        let p = frame(turned);
        let plain = plain_control(&mut s, &p);
        let past = s.active().unwrap().history.past_len();
        crop(&mut s, p, true);
        pixel(doc(&s), ids.background, x, y, WHITE);
        unchanged(doc(&s), &plain, &[ids.quads, ids.small, ids.edge, ids.hidden, ids.text]);
        named_one_step(&s, past, "Content-aware Crop");
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(doc(&s), &original);
    }
}

/// Verifies Background-only fill for ineligible active layers, also as the Layer 0 that Delete
/// Cropped Pixels off makes of it, and the active layer's fill above that Layer 0 (#28487).
/// Which active layers take the fill from the Background is a pure function of the layer tree, checked for every
/// unmeasured state (type, hidden, each lock, hidden or locked ancestor) by `crop_fill`'s
/// `only_a_visible_unlocked_active_raster_takes_the_fill`. Through the command, straight and
/// turned, run one state the layer itself rules out (type), one an ancestor rules out (a locked
/// group), and the type layer and an eligible one with Delete Cropped Pixels off.
#[test]
fn unmeasured_active_targets_keep_the_background_target_with_delete_on_and_off() {
    let (source, ids) = scene();
    for turned in [false, true] {
        let (x, y) = extension_sample();
        for (text, locked_group, delete) in [(true, false, true), (false, true, true), (true, false, false), (false, false, false)] {
            // Reuse the fixture pixels while giving each pair of crops independent history.
            let mut original = doc(&source).clone();
            original.id = photocraft_doc::DocId::fresh();
            let mut s = Session::new();
            s.add_document(original, None);
            s.tools.background = source.tools.background;
            let active = if text { ids.text } else { ids.quads };
            if locked_group {
                s.edit("Group active", |d, _| {
                    let i = d.layers.iter().position(|layer| layer.id == active).unwrap();
                    let child = d.layers.remove(i);
                    let mut group = Layer::group("Ancestor", vec![child]);
                    assert!(group.locks.set("pixels", true));
                    d.layers.insert(i, group);
                    Ok(())
                })
                .unwrap();
            }
            select(&mut s, active);
            let mut p = frame(turned);
            p["deleteCroppedPixels"] = json!(delete);
            let plain = plain_control(&mut s, &p);
            crop(&mut s, p, true);
            assert_eq!(doc(&s).background().is_some(), delete, "Delete Cropped Pixels off unlocks the Background");
            if text || locked_group {
                pixel(doc(&s), ids.background, x, y, WHITE);
                unchanged(doc(&s), &plain, &[ids.quads, ids.small, ids.edge, ids.hidden, ids.text]);
            } else {
                assert!(doc(&s).layer(ids.quads).unwrap().surface().unwrap().rgba(x, y)[3] > 0.9, "the active layer is synthesised");
                unchanged(doc(&s), &plain, &[ids.background, ids.small, ids.edge, ids.hidden, ids.text]);
            }
        }
    }
}

/// Checks the plain history name for interior crops and crops with synthesis disabled.
#[test]
fn no_fill_or_content_aware_off_keeps_the_crop_history_name() {
    for (p, aware) in [
        (json!({"x":20,"y":20,"width":40,"height":30}), true),
        (json!({"x":20,"y":20,"width":40,"height":30,"angle":10}), true),
        (frame(false), false),
        (frame(true), false),
    ] {
        let (mut s, ids) = scene();
        select(&mut s, ids.quads);
        let past = s.active().unwrap().history.past_len();
        crop(&mut s, p, aware);
        named_one_step(&s, past, "Crop");
    }
}

/// Gives exactly one target a strip of held pixels outside the original canvas.
fn overhang_scene(held_active: bool) -> (Session, LayerId, LayerId) {
    let mut s = Session::new();
    s.execute("file.new", json!({"width":64,"height":48,"background":"white"})).unwrap();
    s.execute("tools.setColors", json!({"background":"#ff00ff"})).unwrap();
    let (bg, active) = s
        .edit("Distinct hidden pixels", |d, active| {
            let bg = d.background().unwrap().id;
            let mut layer = raster(d, "Active", Rect::new(0, 0, 64, 48), GREEN);
            let fmt = d.pixel_format();
            let surf = if held_active { layer.surface_mut().unwrap() } else { d.layer_mut(bg).unwrap().surface_mut().unwrap() };
            surf.fill_rect(Rect::new(-16, 0, 0, 48), &photocraft_raster::from_rgba(&fmt, if held_active { BLUE } else { RED }));
            let id = layer.id;
            d.layers.push(layer);
            *active = Some(id);
            Ok((bg, id))
        })
        .unwrap();
    (s, bg, active)
}

/// Confirms that held pixels protect only the layer that owned them before the turn, and that the
/// Background is the plain crop's either way.
#[test]
fn turned_hidden_overhang_coverage_belongs_to_each_layer() {
    for held_active in [false, true] {
        let (mut s, bg, active) = overhang_scene(held_active);
        let p = json!({"x":-10,"y":14,"width":20,"height":20,"angle":45});
        let plain = plain_control(&mut s, &p);
        crop(&mut s, p, true);
        unchanged(doc(&s), &plain, &[bg]);
        let mut held_pixels = 0;
        for y in 0..20 {
            for x in 0..20 {
                let held = if held_active { active } else { bg };
                if !held_active {
                    pixel(doc(&s), active, x, y, GREEN);
                }
                let px = doc(&s).layer(held).unwrap().surface().unwrap().rgba(x, y);
                let color = if held_active { BLUE } else { RED };
                held_pixels += usize::from(px.iter().zip(color).all(|(a, b)| (a - b).abs() < 0.06));
            }
        }
        assert!(held_pixels >= 100, "the target's own hidden pixels survive: {held_pixels}");
    }
}

/// An empty active raster leaves the successful Background fill and undo step intact.
#[test]
fn donorless_active_layer_keeps_the_background_fill() {
    for turned in [false, true] {
        let (x, y) = extension_sample();
        let (mut s, ids) = scene();
        let empty = s
            .edit("Empty target", |d, active| {
                let layer = Layer::raster("Empty", d.pixel_format());
                let id = layer.id;
                d.layers.push(layer);
                *active = Some(id);
                Ok(id)
            })
            .unwrap();
        assert_ne!(empty, ids.background);
        let before = doc(&s).clone();
        let p = frame(turned);
        let plain = plain_control(&mut s, &p);
        let past = s.active().unwrap().history.past_len();
        crop(&mut s, p, true);
        pixel(doc(&s), ids.background, x, y, WHITE);
        unchanged(doc(&s), &plain, &[empty, ids.quads, ids.small, ids.edge, ids.hidden, ids.text]);
        assert_eq!(s.active().unwrap().active_layer, Some(empty));
        named_one_step(&s, past, "Content-aware Crop");
        undo_redo(&mut s, &before);
    }
}

/// Confirms the active layer's own colour and the background colour at every RGB depth.
#[test]
fn layer_and_background_colours_remain_native_at_each_rgb_depth() {
    for depth in [8, 16, 32] {
        let mut s = Session::new();
        s.execute("file.new", json!({"width":32,"height":24,"depth":depth,"background":"white"})).unwrap();
        s.execute("tools.setColors", json!({"background":"#ff00ff"})).unwrap();
        let (bg, active) = s
            .edit("Own colours", |d, active| {
                let bg = d.background().unwrap().id;
                let layer = raster(d, "Green", Rect::new(0, 0, 32, 24), GREEN);
                let id = layer.id;
                d.layers.push(layer);
                *active = Some(id);
                Ok((bg, id))
            })
            .unwrap();
        crop(&mut s, json!({"x":0,"y":0,"width":40,"height":24}), true);
        pixel(doc(&s), bg, 36, 12, MAGENTA);
        pixel(doc(&s), active, 36, 12, GREEN);
    }
}
