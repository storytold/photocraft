//! #30828: a layer-based slice covers only what the layer's pixel mask reveals. Not measured, so unchanged: disabled
//! masks, vector masks, soft edges, density, feather, a mask that hides everything, clipped layers, effects.

use super::*;
use photocraft_doc::LayerId;
use serde_json::json;

const MASK_RECT: [i32; 4] = [50, 50, 50, 40];

fn session_with_layer() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 600, "height": 400})).unwrap();
    let id = s
        .edit("paint", |doc, active| {
            let mut l = Layer::raster("art", doc.pixel_format());
            l.surface_mut().unwrap().fill_rect(Rect::new(50, 50, 150, 130), &[1.0; 4]);
            let id = doc.insert_above(None, l);
            *active = Some(id);
            Ok(id)
        })
        .unwrap();
    (s, id)
}

fn add_mask(s: &mut Session, r: [i32; 4]) {
    s.execute("select.rect", json!({"x": r[0], "y": r[1], "width": r[2], "height": r[3]})).unwrap();
    s.execute("layer.layerMask.revealSelection", json!({})).unwrap();
}

fn slice_rect(s: &Session) -> Rect {
    s.active().unwrap().doc.slices.list[0].rect
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

fn mask_mut(s: &mut Session, id: LayerId, f: impl FnOnce(&mut photocraft_doc::LayerMask)) {
    s.edit("mask", |doc, _| {
        f(doc.layer_mut(id).unwrap().mask.as_mut().unwrap());
        Ok(())
    })
    .unwrap();
}

#[test]
fn slice_covers_only_what_the_mask_reveals() {
    let (mut s, _) = session_with_layer();
    add_mask(&mut s, MASK_RECT);
    s.execute("layer.newLayerBasedSlice", json!({})).unwrap();
    assert_eq!(slice_rect(&s), Rect::new(50, 50, 100, 90));
}

/// 16- and 32-bit documents keep their masks at the document's depth; they are measured the same way.
#[test]
fn slice_covers_only_what_the_mask_reveals_at_16_and_32_bits() {
    for depth in [16, 32] {
        let (mut s, id) = session_with_layer();
        s.execute(&format!("image.mode.bits{depth}"), json!({})).unwrap();
        add_mask(&mut s, MASK_RECT);
        let sample = s.active().unwrap().doc.layer(id).unwrap().mask.as_ref().unwrap().surface.format().sample;
        assert_eq!(sample.bytes(), depth / 8, "the mask is {depth}-bit");
        s.execute("layer.newLayerBasedSlice", json!({})).unwrap();
        assert_eq!(slice_rect(&s), Rect::new(50, 50, 100, 90), "{depth}-bit");
        // A soft (partly revealing) pixel leaves the whole layer, as at 8 bits.
        mask_mut(&mut s, id, |m| m.surface.fill_rect(Rect::new(120, 60, 121, 61), &[0.5]));
        s.execute("view.lockSlices", json!({"on": false})).unwrap();
        assert_eq!(slice_rect(&s), Rect::new(50, 50, 150, 130), "{depth}-bit, soft pixel");
    }
}

#[test]
fn adding_and_deleting_the_mask_updates_the_slice_without_a_history_state() {
    let (mut s, _) = session_with_layer();
    s.execute("layer.newLayerBasedSlice", json!({})).unwrap();
    assert_eq!(slice_rect(&s), Rect::new(50, 50, 150, 130));
    add_mask(&mut s, MASK_RECT);
    assert_eq!(slice_rect(&s), Rect::new(50, 50, 100, 90));
    let before = steps(&s);
    s.execute("layer.layerMask.delete", json!({})).unwrap();
    assert_eq!(slice_rect(&s), Rect::new(50, 50, 150, 130));
    assert_eq!(steps(&s), before + 1, "only the delete itself is a step");
}

/// Cases that keep today's slice, the whole layer.
#[test]
fn unmeasured_masks_keep_the_whole_layer() {
    let whole = Rect::new(50, 50, 150, 130);
    type Tweak = fn(&mut photocraft_doc::LayerMask);
    let cases: [(&str, Tweak); 4] = [
        ("disabled", |m| m.enabled = false),
        ("density", |m| m.density = 0.5),
        ("feather", |m| m.feather = 4.0),
        ("soft edge", |m| m.surface.fill_rect(Rect::new(100, 50, 101, 90), &[0.5])),
    ];
    for (name, tweak) in cases {
        let (mut s, id) = session_with_layer();
        add_mask(&mut s, MASK_RECT);
        s.execute("layer.newLayerBasedSlice", json!({})).unwrap();
        mask_mut(&mut s, id, tweak);
        s.execute("view.lockSlices", json!({"on": false})).unwrap();
        assert_eq!(slice_rect(&s), whole, "{name}");
    }
    // A mask that hides everything.
    let (mut s, _) = session_with_layer();
    s.execute("layer.layerMask.hideAll", json!({})).unwrap();
    s.execute("layer.newLayerBasedSlice", json!({})).unwrap();
    assert_eq!(slice_rect(&s), whole, "hide all");
    // A mask that reveals everything.
    let (mut s, _) = session_with_layer();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("layer.newLayerBasedSlice", json!({})).unwrap();
    assert_eq!(slice_rect(&s), whole, "reveal all");
}

#[test]
fn a_layer_without_a_mask_keeps_its_pixel_bounds() {
    let (mut s, _) = session_with_layer();
    s.execute("layer.newLayerBasedSlice", json!({})).unwrap();
    assert_eq!(slice_rect(&s), Rect::new(50, 50, 150, 130));
}

#[test]
fn layer_comps_still_use_the_pixel_bounds() {
    let (mut s, id) = session_with_layer();
    add_mask(&mut s, MASK_RECT);
    let l = s.active().unwrap().doc.layer(id).unwrap().clone();
    assert_eq!(photocraft_doc::comps::position_bounds(&l), Rect::new(50, 50, 150, 130));
}

/// A masked layer that also has a vector mask, effects or clipping slices as the same layer without the mask does.
#[test]
fn vector_mask_effects_and_clipping_keep_today_s_bounds() {
    type Setup = fn(&mut Session, LayerId);
    let cases: [(&str, Setup); 3] = [
        ("vector mask", |s, id| {
            s.edit("vm", |doc, _| {
                doc.layer_mut(id).unwrap().vector_mask = Some(photocraft_doc::vector::VectorMask::new(Default::default()));
                Ok(())
            })
            .unwrap()
        }),
        ("effects", |s, _| {
            s.execute("layer.layerStyle.dropShadow", json!({"distance": 10, "size": 4})).unwrap();
        }),
        ("clipped", |s, id| {
            s.edit("clip", |doc, _| {
                doc.layer_mut(id).unwrap().clipped = true;
                Ok(())
            })
            .unwrap()
        }),
    ];
    for (name, setup) in cases {
        let mut rects = Vec::new();
        for masked in [false, true] {
            let (mut s, id) = session_with_layer();
            setup(&mut s, id);
            if masked {
                add_mask(&mut s, MASK_RECT);
            }
            s.execute("layer.newLayerBasedSlice", json!({})).unwrap();
            rects.push(slice_rect(&s));
        }
        assert_eq!(rects[0], rects[1], "{name}");
    }
}

/// A change no command's re-fit has followed (as when that re-fit couldn't read the mask): the listing and Save for Web
/// re-fit before they read the slice.
#[test]
fn listing_and_save_for_web_refit_the_slice_before_reading_it() {
    let (mut s, id) = session_with_layer();
    add_mask(&mut s, MASK_RECT);
    s.execute("layer.newLayerBasedSlice", json!({})).unwrap();
    mask_mut(&mut s, id, |m| m.enabled = false);
    let listed = s.execute("slice.list", json!({})).unwrap();
    assert!(listed["slices"].as_array().unwrap().iter().any(|sl| sl["origin"] == "layer" && sl["rect"] == json!([50, 50, 100, 80])), "{listed}");

    mask_mut(&mut s, id, |m| m.enabled = true);
    crate::web_cmds::save_for_web_with_writer(&mut s, &json!({"dir": "out", "slices": "user"}), &mut |_, _| Ok(())).unwrap();
    assert_eq!(slice_rect(&s), Rect::new(50, 50, 100, 90));
}

/// Save for Web drops a floating piece itself: the slice it writes is the one of the moved mask.
#[test]
fn save_for_web_writes_the_slice_of_a_floating_mask_move() {
    let (mut s, _) = session_with_layer();
    add_mask(&mut s, MASK_RECT);
    s.execute("layer.newLayerBasedSlice", json!({})).unwrap();
    let [x, y, width, height] = MASK_RECT;
    s.execute("select.rect", json!({"x": x, "y": y, "width": width, "height": height})).unwrap();
    s.execute("select.float", json!({"target": "mask", "copy": true, "dx": 20})).unwrap();
    let mut widths = Vec::new();
    let params = json!({"dir": "out", "slices": "user", "format": "png24"});
    crate::web_cmds::save_for_web_with_writer(&mut s, &params, &mut |_, png| {
        // The width in a PNG's header.
        widths.push(u32::from_be_bytes(png[16..20].try_into().unwrap()));
        Ok(())
    })
    .unwrap();
    assert_eq!(widths, [70]);
    assert_eq!(slice_rect(&s), Rect::new(50, 50, 120, 90));
}
