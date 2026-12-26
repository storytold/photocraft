//! #28487: with Delete Cropped Pixels off a synthesising crop makes the Background "Layer 0", as the
//! plain crop does, and fills the same layer as with it on: the active pixel layer, or the
//! Background when it is the only layer.
//!
//! The measured scene at a fifth of its size: a striped Background, an active layer of four coloured
//! blocks, magenta as the background colour, the frame grown to the right by a quarter. Turned crops
//! weren't measured; they follow the same rule.

use photocraft_doc::{Document, Layer, LayerId};
use photocraft_geom::Rect;
use photocraft_raster::from_rgba;
use serde_json::{Value, json};

use crate::Session;

const ORANGE: [f32; 4] = [1.0, 0.5, 0.0, 1.0];
const TEAL: [f32; 4] = [0.0, 0.5, 0.5, 1.0];
const CANVAS: Rect = Rect::new(0, 0, 80, 60);
const BLOCKS: Rect = Rect::new(20, 15, 60, 45);
/// The canvas the straight frame adds.
const STRIP: Rect = Rect::new(80, 0, 100, 60);
/// A corner the turned frame uncovers.
const CORNER: Rect = Rect::new(0, 0, 4, 4);

/// The striped Background alone, active.
fn striped() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 80, "height": 60, "background": "white"})).unwrap();
    s.execute("tools.setColors", json!({"background": "#ff00ff"})).unwrap();
    let id = s
        .edit("Stripes", |doc, active| {
            let fmt = doc.pixel_format();
            let bg = doc.background_mut().unwrap();
            for i in 0..15 {
                let stripe = Rect::new(0, i * 4, 80, i * 4 + 4);
                bg.surface_mut().unwrap().fill_rect(stripe, &from_rgba(&fmt, if i % 2 == 0 { ORANGE } else { TEAL }));
            }
            *active = Some(bg.id);
            Ok(bg.id)
        })
        .unwrap();
    (s, id)
}

/// The striped Background and the active layer of blocks, which `edit` can change.
fn blocks(edit: impl FnOnce(&mut Layer)) -> (Session, LayerId, LayerId) {
    let (mut s, bg) = striped();
    let id = s
        .edit("Blocks", |doc, active| {
            let fmt = doc.pixel_format();
            let mut layer = Layer::raster("Blocks", fmt);
            let (cx, cy) = (40, 30);
            for (r, color) in [
                (Rect::new(BLOCKS.x0, BLOCKS.y0, cx, cy), [1.0, 0.0, 0.0, 1.0]),
                (Rect::new(cx, BLOCKS.y0, BLOCKS.x1, cy), [0.0, 1.0, 0.0, 1.0]),
                (Rect::new(BLOCKS.x0, cy, cx, BLOCKS.y1), [0.0, 0.0, 1.0, 1.0]),
                (Rect::new(cx, cy, BLOCKS.x1, BLOCKS.y1), [1.0, 1.0, 0.0, 1.0]),
            ] {
                layer.surface_mut().unwrap().fill_rect(r, &from_rgba(&fmt, color));
            }
            edit(&mut layer);
            let id = layer.id;
            doc.layers.push(layer);
            *active = Some(id);
            Ok(id)
        })
        .unwrap();
    (s, bg, id)
}

fn grown() -> Value {
    json!({"x": 0, "y": 0, "width": 100, "height": 60})
}

fn turned() -> Value {
    json!({"x": 0, "y": 0, "width": 80, "height": 60, "angle": 10})
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn crop(s: &mut Session, frame: &Value, delete: bool, aware: bool) {
    let mut p = frame.clone();
    p["deleteCroppedPixels"] = json!(delete);
    p["contentAware"] = json!(aware);
    s.execute("image.crop", p).unwrap();
}

/// The document after `frame`, with the crop undone again.
fn cropped(s: &mut Session, frame: &Value, delete: bool, aware: bool) -> Document {
    crop(s, frame, delete, aware);
    let after = doc(s).clone();
    s.execute("edit.undo", json!({})).unwrap();
    after
}

fn pixels(d: &Document, id: LayerId, area: Rect) -> Vec<[f32; 4]> {
    let surf = d.layer(id).unwrap().surface().unwrap();
    (area.y0..area.y1).flat_map(|y| (area.x0..area.x1).map(move |x| (x, y))).map(|(x, y)| surf.rgba(x, y)).collect()
}

fn assert_layer_0(d: &Document, id: LayerId, what: &str) {
    assert!(d.background().is_none(), "{what}: no Background left");
    let layer = d.layer(id).unwrap();
    assert_eq!(layer.name, "Layer 0", "{what}");
    assert!(!layer.locks.any(), "{what}: unlocked");
}

/// One step with the synthesised crop's name, and undo restores `before` (size, bounds, Background).
fn assert_one_step(s: &mut Session, past: usize, before: &Document, what: &str) {
    let history = &s.active().unwrap().history;
    assert_eq!(history.undo_label(), Some("Content-aware Crop"), "{what}");
    assert_eq!(history.past_len(), past + 1, "{what}: one step");
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(doc(s), before, "{what}: undo restores everything");
    assert!(doc(s).background().is_some(), "{what}");
}

#[test]
fn the_active_layer_is_synthesised_above_a_transparent_layer_0() {
    for (frame, area) in [(grown(), STRIP), (turned(), CORNER)] {
        let what = frame.to_string();
        let (mut s, bg, active) = blocks(|_| {});
        let before = doc(&s).clone();
        let plain = cropped(&mut s, &frame, false, false);
        let delete_on = (area == STRIP).then(|| cropped(&mut s, &frame, true, true));
        let past = s.active().unwrap().history.past_len();

        crop(&mut s, &frame, false, true);
        let d = doc(&s);
        assert_layer_0(d, bg, &what);
        assert_eq!(d.layer(bg), plain.layer(bg), "{what}: Layer 0 is the plain crop's");
        assert!(pixels(d, bg, area).iter().all(|px| px[3] == 0.0), "{what}: Layer 0 is transparent in the new area");
        assert!(pixels(d, active, area).iter().all(|px| px[3] > 0.9), "{what}: the active layer is synthesised");
        if let Some(delete_on) = delete_on {
            let bounds = |id| d.layer(id).unwrap().surface().unwrap().content_bounds();
            assert_eq!(bounds(bg), CANVAS, "{what}: Layer 0 keeps its size");
            assert_eq!(bounds(active), Rect::new(BLOCKS.x0, 0, STRIP.x1, STRIP.y1), "{what}");
            assert_eq!(pixels(d, active, area), pixels(&delete_on, active, area), "{what}: the values of Delete Cropped Pixels on");
        }
        assert_one_step(&mut s, past, &before, &what);
    }
}

#[test]
fn a_lone_background_is_synthesised_as_layer_0() {
    for (frame, area) in [(grown(), STRIP), (turned(), CORNER)] {
        let what = frame.to_string();
        let (mut s, bg) = striped();
        let before = doc(&s).clone();
        let delete_on = (area == STRIP).then(|| cropped(&mut s, &frame, true, true));
        let past = s.active().unwrap().history.past_len();

        crop(&mut s, &frame, false, true);
        let d = doc(&s);
        assert_layer_0(d, bg, &what);
        assert!(pixels(d, bg, area).iter().all(|px| px[3] > 0.9), "{what}: Layer 0 is synthesised");
        if let Some(delete_on) = delete_on {
            assert_eq!(pixels(d, bg, area), pixels(&delete_on, bg, area), "{what}: the values of Delete Cropped Pixels on");
        }
        assert_one_step(&mut s, past, &before, &what);
    }
}

/// An active layer the fill can't go to (not measured) leaves it to the former Background, as with
/// Delete Cropped Pixels on: the crop neither fails nor fills a locked or hidden layer.
#[test]
fn an_unusable_active_layer_leaves_the_fill_to_layer_0() {
    type Edit = fn(&mut Layer);
    let edits: [(&str, Edit, Value, Rect); 2] = [
        ("locked", |l| assert!(l.locks.set("pixels", true)), turned(), CORNER),
        ("empty", |l| l.surface_mut().unwrap().fill_rect(BLOCKS, &[0.0; 4]), grown(), STRIP),
    ];
    for (what, edit, frame, area) in edits {
        let what = format!("{what}, {frame}");
        let (mut s, bg, active) = blocks(edit);
        let before = doc(&s).clone();
        let plain = cropped(&mut s, &frame, false, false);
        let past = s.active().unwrap().history.past_len();
        crop(&mut s, &frame, false, true);
        let d = doc(&s);
        assert_layer_0(d, bg, &what);
        assert!(pixels(d, bg, area).iter().all(|px| px[3] > 0.9), "{what}: Layer 0 is synthesised");
        assert_eq!(d.layer(active), plain.layer(active), "{what}: the active layer is the plain crop's");
        assert_one_step(&mut s, past, &before, &what);
    }
}

/// An active layer whose look wasn't measured is filled together with Layer 0, as with the
/// Background with Delete Cropped Pixels on, so Layer 0's hidden pixels don't make a plain crop.
#[test]
fn a_translucent_active_layer_is_filled_together_with_layer_0() {
    for (frame, area) in [(grown(), STRIP), (turned(), CORNER)] {
        let what = frame.to_string();
        let (mut s, bg, active) = blocks(|l| l.opacity = 0.5);
        s.edit("Hidden", |doc, _| {
            let teal = from_rgba(&doc.pixel_format(), TEAL);
            doc.background_mut().unwrap().surface_mut().unwrap().fill_rect(Rect::new(80, 0, 90, 60), &teal);
            Ok(())
        })
        .unwrap();
        let before = doc(&s).clone();
        let past = s.active().unwrap().history.past_len();
        crop(&mut s, &frame, false, true);
        let d = doc(&s);
        assert_layer_0(d, bg, &what);
        for id in [bg, active] {
            assert!(pixels(d, id, area).iter().all(|px| px[3] > 0.9), "{what}: both layers are synthesised");
        }
        assert_one_step(&mut s, past, &before, &what);
    }
}

/// A strip too far from the active layer's pixels to sample within the memory limit doesn't refuse
/// the crop: the active layer stays transparent there and Layer 0 takes the fill, also when another
/// strip near those pixels is filled on the active layer.
#[test]
fn a_strip_too_far_from_the_active_pixels_goes_to_layer_0() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 400, "background": "white"})).unwrap();
    let (bg, id) = s
        .edit("Low", |doc, active| {
            let fmt = doc.pixel_format();
            let mut layer = Layer::raster("Low", fmt);
            layer.surface_mut().unwrap().fill_rect(Rect::new(0, 380, 40, 400), &from_rgba(&fmt, TEAL));
            let id = layer.id;
            doc.layers.push(layer);
            *active = Some(id);
            Ok((doc.background().unwrap().id, id))
        })
        .unwrap();
    // Without a near strip, then with one within and past the limit.
    for (bottom, cap, own) in [(400, 0, false), (410, super::MAX_WIDENED_SAMPLE_BYTES, true), (410, 0, false)] {
        let r = Rect::new(0, -10, 40, bottom);
        let plain = cropped(&mut s, &json!({"x": r.x0, "y": r.y0, "width": r.width(), "height": r.height()}), false, false);
        assert_layer_0(&plain, bg, "plain crop");
        let what = format!("bottom {bottom}, cap {cap}");
        let mut d = plain.clone();
        assert!(super::fill_uncovered_within(&mut d, Some(id), &super::Coverage::crop(r, 40, 400), Some(bg), cap).unwrap(), "{what}");
        let filled = |id, area| pixels(&d, id, area).iter().all(|px| px[3] > 0.9);
        let far = Rect::new(0, 0, 40, 10);
        assert_eq!((filled(id, far), filled(bg, far)), (own, !own), "{what}: the far strip");
        if bottom > 400 {
            assert!(filled(id, Rect::new(0, 410, 40, 420)), "{what}: the near strip is the active layer's");
        }
    }
}
