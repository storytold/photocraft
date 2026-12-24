//! #28486: without a Background, a synthesising crop extends the active pixel layer from its own
//! visible pixels, exactly as it does above a Background, with Delete Cropped Pixels on or off.
//!
//! The measured scene at a fifth of its size: a full lower layer, an active layer of four coloured
//! blocks with transparency around them, the frame grown to the right by a quarter.

use photocraft_doc::{Document, Layer, LayerId};
use photocraft_geom::Rect;
use photocraft_raster::from_rgba;
use serde_json::{Value, json};

use crate::Session;

const TEAL: [f32; 4] = [0.0, 0.5, 0.5, 1.0];
const BLOCKS: Rect = Rect::new(20, 15, 60, 45);
/// The canvas the straight frame adds.
const STRIP: Rect = Rect::new(80, 0, 100, 60);

/// A Background and the active layer of blocks, which `edit` can change.
fn scene(edit: impl FnOnce(&mut Document, LayerId)) -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 80, "height": 60, "background": "white"})).unwrap();
    let (lower, id) = s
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
            let id = layer.id;
            doc.layers.push(layer);
            edit(doc, id);
            *active = Some(id);
            Ok((doc.background().unwrap().id, id))
        })
        .unwrap();
    (s, lower, id)
}

/// Makes the Background a normal layer.
fn unlock(s: &mut Session) {
    s.edit("Layer 0", |doc, _| {
        let layer = doc.background_mut().unwrap();
        layer.name = "Layer 0".into();
        layer.locks = Default::default();
        Ok(())
    })
    .unwrap();
    assert!(doc(s).background().is_none());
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

fn crop(s: &mut Session, mut frame: Value, delete: bool, aware: bool) {
    frame["deleteCroppedPixels"] = json!(delete);
    frame["contentAware"] = json!(aware);
    s.execute("image.crop", frame).unwrap();
}

fn plain(s: &mut Session, frame: &Value, delete: bool) -> Document {
    crop(s, frame.clone(), delete, false);
    let plain = doc(s).clone();
    s.execute("edit.undo", json!({})).unwrap();
    plain
}

fn step(s: &Session) -> Option<&str> {
    s.active().unwrap().history.undo_label()
}

#[test]
fn a_partly_transparent_layer_is_extended_as_above_a_background() {
    for (frame, area) in [(grown(), STRIP), (turned(), Rect::new(0, 0, 4, 4))] {
        let (mut s, lower, active) = scene(|_, _| {});
        crop(&mut s, frame.clone(), true, true);
        let above_background = doc(&s).clone();
        s.execute("edit.undo", json!({})).unwrap();
        unlock(&mut s);
        for delete in [true, false] {
            let what = format!("{frame}, delete {delete}");
            let before = doc(&s).clone();
            let plain = plain(&mut s, &frame, delete);
            let past = s.active().unwrap().history.past_len();
            crop(&mut s, frame.clone(), delete, true);

            let surf = doc(&s).layer(active).unwrap().surface().unwrap();
            for y in area.y0..area.y1 {
                for x in area.x0..area.x1 {
                    let px = surf.rgba(x, y);
                    assert!(px[3] > 0.9, "{what}: ({x}, {y}) is synthesised: {px:?}");
                    // No block is light in all three channels, unlike the white layer below.
                    assert!(px[..3].iter().any(|c| *c < 0.5), "{what}: ({x}, {y}) has the layer's own colours: {px:?}");
                }
            }
            if area == STRIP {
                assert_eq!(surf.content_bounds(), Rect::new(BLOCKS.x0, 0, STRIP.x1, STRIP.y1), "{what}");
            }
            if delete || area == STRIP {
                let want = above_background.layer(active).unwrap().surface().unwrap();
                assert_eq!(surf, want, "{what}: the same pixels as above a Background");
            }
            assert_eq!(doc(&s).layer(lower), plain.layer(lower), "{what}: the other layer is the plain crop's");
            assert_eq!(step(&s), Some("Content-aware Crop"), "{what}");
            assert_eq!(s.active().unwrap().history.past_len(), past + 1, "{what}: one step");
            s.execute("edit.undo", json!({})).unwrap();
            assert_eq!(doc(&s), &before, "{what}: undo restores everything");
        }
    }
}

/// With nothing visible inside the frame to sample the crop is the plain one, in name and in pixels:
/// what the layer holds past the old canvas isn't erased.
#[test]
fn a_crop_that_adds_no_visible_pixels_is_a_plain_crop() {
    for past_canvas in [false, true] {
        let (mut s, _, _) = scene(|doc, id| {
            let fmt = doc.pixel_format();
            let surf = doc.layer_mut(id).unwrap().surface_mut().unwrap();
            surf.fill_rect(BLOCKS, &[0.0; 4]);
            if past_canvas {
                surf.fill_rect(Rect::new(85, 10, 95, 20), &from_rgba(&fmt, TEAL));
            }
        });
        unlock(&mut s);
        for frame in [grown(), turned()] {
            for delete in [true, false] {
                let what = format!("{frame}, delete {delete}, pixels past the canvas {past_canvas}");
                let plain = plain(&mut s, &frame, delete);
                crop(&mut s, frame.clone(), delete, true);
                assert_eq!(step(&s), Some("Crop"), "{what}");
                assert_eq!(doc(&s).layers, plain.layers, "{what}");
                s.execute("edit.undo", json!({})).unwrap();
            }
        }
    }
}

/// A new strip too far from the layer's pixels to sample within the memory limit doesn't refuse the
/// crop: it stays transparent, and a strip near them is still filled.
#[test]
fn a_strip_too_far_from_the_pixels_stays_transparent() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 400, "background": "transparent"})).unwrap();
    let id = s
        .edit("Low", |doc, active| {
            let fmt = doc.pixel_format();
            let mut layer = Layer::raster("Low", fmt);
            layer.surface_mut().unwrap().fill_rect(Rect::new(0, 380, 40, 400), &from_rgba(&fmt, TEAL));
            let id = layer.id;
            doc.layers = vec![layer].into();
            *active = Some(id);
            Ok(id)
        })
        .unwrap();
    assert!(doc(&s).background().is_none());
    for (bottom, near) in [(400, false), (410, true)] {
        let r = Rect::new(0, -10, 40, bottom);
        let grown = plain(&mut s, &json!({"x": r.x0, "y": r.y0, "width": r.width(), "height": r.height()}), true);
        let fill = |cap| {
            let mut doc = grown.clone();
            let filled = super::fill_uncovered_within(&mut doc, Some(id), &super::Coverage::crop(r, 40, 400), true, cap).unwrap();
            let alpha = |y| doc.layer(id).unwrap().surface().unwrap().rgba(20, y)[3];
            (filled, alpha(5) > 0.9, near && alpha(415) > 0.9)
        };
        assert_eq!(fill(super::MAX_WIDENED_SAMPLE_BYTES), (true, true, near), "within the limit, bottom {bottom}");
        assert_eq!(fill(0), (near, false, near), "past the limit, bottom {bottom}");
    }
}

/// A new strip so long that its normal sampling window holds nothing of the old canvas: past the
/// limit there is not even transparency to sample, and the crop is still a plain one.
#[test]
fn a_long_strip_past_the_limit_is_a_plain_crop() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 50, "background": "transparent"})).unwrap();
    let id = s
        .edit("Left", |doc, active| {
            let fmt = doc.pixel_format();
            let mut layer = Layer::raster("Left", fmt);
            layer.surface_mut().unwrap().fill_rect(Rect::new(0, 0, 20, 50), &from_rgba(&fmt, TEAL));
            let id = layer.id;
            doc.layers = vec![layer].into();
            *active = Some(id);
            Ok(id)
        })
        .unwrap();
    let mut grown = plain(&mut s, &json!({"x": 0, "y": 0, "width": 1800, "height": 50}), true);
    let before = grown.clone();
    let cov = super::Coverage::crop(Rect::new(0, 0, 1800, 50), 100, 50);
    assert!(!super::fill_uncovered_within(&mut grown, Some(id), &cov, true, 0).unwrap());
    assert_eq!(grown, before);
}
