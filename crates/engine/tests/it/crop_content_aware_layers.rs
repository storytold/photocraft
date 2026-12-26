//! #10868, #28485: crop fill synthesises an editable active raster from its own pixels and leaves the
//! Background below it in the background colour.

use photocraft_doc::{Document, Layer, LayerContent, LayerId, TextLayer};
use photocraft_engine::Session;
use photocraft_geom::Rect;
use serde_json::{Value, json};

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

/// The fill adds the new strip from the active layer's own pixels, though it covers only a quarter of
/// the canvas, and changes neither its old pixels nor any other layer.
#[test]
fn straight_crop_fills_the_active_layer_over_a_background_colour_strip() {
    let (mut s, ids) = scene();
    select(&mut s, ids.edge);
    let before = doc(&s).clone();
    let p = frame(false);
    let plain = plain_control(&mut s, &p);
    let past = s.active().unwrap().history.past_len();
    crop(&mut s, p, true);
    let d = doc(&s);
    let (x, y) = extension_sample();
    pixel(d, ids.background, x, y, MAGENTA);
    pixel(d, ids.edge, x, y, BLUE);
    assert_eq!(d.layer(ids.edge).unwrap().surface().unwrap().content_bounds(), Rect::new(600 / DIVISOR, 0, 900 / DIVISOR, 500 / DIVISOR));
    covered_as_plain(d, &plain, ids.edge, Rect::new(0, 0, 800 / DIVISOR, 500 / DIVISOR));
    unchanged(d, &plain, &[ids.background, ids.quads, ids.small, ids.hidden, ids.text]);
    named_one_step(&s, past, "Content-aware Crop");
    undo_redo(&mut s, &before);
}

/// The corners far from the active layer's pixels are filled from those pixels too, and the turn
/// leaves every other layer as the plain crop does.
#[test]
fn turned_crop_fills_corners_far_from_the_active_layers_pixels() {
    let (mut s, ids) = scene();
    select(&mut s, ids.edge);
    let before = doc(&s).clone();
    let p = frame(true);
    let plain = plain_control(&mut s, &p);
    let past = s.active().unwrap().history.past_len();
    crop(&mut s, p, true);
    let d = doc(&s);
    let (x, y) = extension_sample();
    pixel(d, ids.background, x, y, MAGENTA);
    pixel(d, ids.edge, x, y, BLUE);
    unchanged(d, &plain, &[ids.background, ids.quads, ids.small, ids.hidden, ids.text]);
    named_one_step(&s, past, "Content-aware Crop");
    undo_redo(&mut s, &before);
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
