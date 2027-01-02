//! Layer › Mask All Objects makes one empty, masked Pass Through group per object above the layer
//! and leaves the layer itself alone (#30557).

use photocraft_color::BlendMode;
use photocraft_doc::{Document, Layer, LayerId, LayerMask};
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

/// The issue's picture: a white Background with a red square at 30,30 to 110,110 and a blue one
/// at 170,60 to 260,170.
fn two_squares(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 200, "background": "white", "depth": depth})).unwrap();
    s.edit("Paint the squares", |doc, active| {
        let fmt = doc.pixel_format();
        let (red, blue) = (photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]), photocraft_raster::from_rgba(&fmt, [0.0, 0.0, 1.0, 1.0]));
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(Rect::new(30, 30, 110, 110), &red);
        surface.fill_rect(Rect::new(170, 60, 260, 170), &blue);
        Ok(())
    })
    .unwrap();
    s
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn active_id(s: &Session) -> LayerId {
    s.active().unwrap().active_layer.unwrap()
}

/// The smallest box around the mask's revealing pixels over the canvas.
fn revealed_bounds(m: &LayerMask, canvas: Rect) -> Option<(i32, i32, i32, i32)> {
    let mut b: Option<(i32, i32, i32, i32)> = None;
    for y in canvas.y0..canvas.y1 {
        for x in canvas.x0..canvas.x1 {
            if m.value(x, y) > 0.0 {
                b = Some(b.map_or((x, y, x + 1, y + 1), |(x0, y0, x1, y1)| (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1))));
            }
        }
    }
    b
}

/// The mask reaches one or two pixels past the object on every side, as in the reference.
fn just_past(got: (i32, i32, i32, i32), want: (i32, i32, i32, i32)) -> bool {
    let grow = |a: i32, b: i32| (1..=2).contains(&(b - a));
    grow(got.0, want.0) && grow(got.1, want.1) && grow(want.2, got.2) && grow(want.3, got.3)
}

#[test]
fn two_objects_give_two_empty_pass_through_groups_with_their_own_masks() {
    let mut s = two_squares(8);
    let bg = active_id(&s);
    s.execute("layer.maskAllObjects", json!({})).unwrap();
    let d = doc(&s);
    assert_eq!(d.layers.len(), 3, "two groups directly above the layer");
    assert_eq!(d.layers[0].id, bg, "the source stays at the bottom");
    let canvas = d.bounds();
    let objects = [(30, 30, 110, 110), (170, 60, 260, 170)];
    for (n, (g, object)) in d.layers[1..].iter().zip(objects).enumerate() {
        assert_eq!(g.name, format!("Background Object {}", n + 1));
        assert!(g.is_group(), "{}", g.name);
        assert_eq!(g.children().map(<[Layer]>::len), Some(0), "{} is empty", g.name);
        assert_eq!(g.blend, BlendMode::PassThrough, "{}", g.name);
        let m = g.mask.as_ref().unwrap_or_else(|| panic!("{} has a mask", g.name));
        assert!(m.linked && m.enabled, "{}", g.name);
        let bounds = revealed_bounds(m, canvas).unwrap();
        assert!(just_past(bounds, object), "{}: mask bounds {bounds:?} around object {object:?}", g.name);
        let (cx, cy) = ((object.0 + object.2) / 2, (object.1 + object.3) / 2);
        assert_eq!(m.value(cx, cy), 1.0, "{} reveals its object", g.name);
    }
    // Each mask holds its own object only.
    let (first, second) = (d.layers[1].mask.as_ref().unwrap(), d.layers[2].mask.as_ref().unwrap());
    assert_eq!(first.value(215, 115), 0.0);
    assert_eq!(second.value(70, 70), 0.0);
    assert_eq!(first.value(5, 5), 0.0);
    assert_eq!(second.value(295, 195), 0.0);
}

#[test]
fn the_source_layer_its_name_and_its_mask_do_not_change() {
    let mut s = two_squares(8);
    let bg = active_id(&s);
    let before = doc(&s).layer(bg).unwrap().clone();
    s.execute("layer.maskAllObjects", json!({})).unwrap();
    let d = doc(&s);
    assert!(d.is_background(bg), "a Background stays a Background");
    let after = d.layer(bg).unwrap();
    assert_eq!(after.name, "Background");
    assert!(after.mask.is_none());
    assert_eq!(after.surface().unwrap().read_region(d.bounds()), before.surface().unwrap().read_region(d.bounds()), "pixels unchanged");

    // A layer mask the layer already had stays as it was.
    let mut s = two_squares(8);
    s.execute("layer.new.layerFromBackground", json!({})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    let id = active_id(&s);
    let before = doc(&s).layer(id).unwrap().clone();
    s.execute("layer.maskAllObjects", json!({"layer": id})).unwrap();
    let after = doc(&s).layer(id).unwrap();
    assert_eq!(after.mask, before.mask);
    assert_eq!(after.name, before.name);
    assert_eq!(doc(&s).layers.len(), 3);
}

#[test]
fn the_top_new_group_is_active_and_selected() {
    let mut s = two_squares(8);
    s.execute("layer.maskAllObjects", json!({})).unwrap();
    let top = doc(&s).layers.last().unwrap();
    assert_eq!(top.name, "Background Object 2");
    let top = top.id;
    assert_eq!(active_id(&s), top);
    assert_eq!(s.active().unwrap().selected_layers, vec![top]);
}

#[test]
fn one_history_state_and_one_undo_removes_every_group() {
    let mut s = two_squares(8);
    let bg = active_id(&s);
    let past = s.active().unwrap().history.past_len();
    s.execute("layer.maskAllObjects", json!({})).unwrap();
    let history = &s.active().unwrap().history;
    assert_eq!(history.past_len(), past + 1);
    assert_eq!(history.undo_label(), Some("Mask All Objects"));
    assert_eq!(doc(&s).layers.len(), 3, "both groups come in that one state");
    assert!(s.undo());
    let d = doc(&s);
    assert_eq!(d.layers.len(), 1);
    assert!(d.is_background(bg));
    assert_eq!(active_id(&s), bg);
}

#[test]
fn the_masks_take_the_document_depth() {
    use photocraft_color::SampleType;
    for (depth, sample) in [(8, SampleType::U8), (16, SampleType::U16), (32, SampleType::F32)] {
        let mut s = two_squares(depth);
        s.execute("layer.maskAllObjects", json!({})).unwrap();
        let d = doc(&s);
        assert_eq!(d.layers.len(), 3, "at {depth}");
        for g in &d.layers[1..] {
            assert_eq!(g.mask.as_ref().unwrap().surface.format().sample, sample, "{} at {depth}", g.name);
        }
    }
}

#[test]
fn bad_params_and_a_picture_without_objects_fail_and_change_nothing() {
    let mut s = two_squares(8);
    let past = s.active().unwrap().history.past_len();
    for p in [json!({"layer": "x"}), json!({"layer": 999_999}), json!({"layer": -1}), json!({"bogus": 1}), json!([])] {
        assert!(s.execute("layer.maskAllObjects", p.clone()).is_err(), "{p}");
    }
    assert_eq!(s.active().unwrap().history.past_len(), past);
    assert_eq!(doc(&s).layers.len(), 1);

    // A plain white canvas has no object: today's error, and nothing is added.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 60, "height": 40, "background": "white"})).unwrap();
    let past = s.active().unwrap().history.past_len();
    assert!(s.execute("layer.maskAllObjects", json!({})).is_err());
    assert_eq!(s.active().unwrap().history.past_len(), past);
    assert_eq!(doc(&s).layers.len(), 1);
}

#[test]
fn objects_are_split_by_connectivity_and_capped() {
    use photocraft_algo::selection::Region;
    // Three blobs in a 10x4 box: one 2x2 at the left, one pixel in the middle, a 2x1 at the right
    // touching the middle one diagonally.
    let mut mask = vec![0u8; 40];
    for i in [0, 1, 10, 11] {
        mask[i] = 255;
    }
    mask[14] = 128;
    mask[25] = 200;
    mask[26] = 200;
    mask[38] = 50;
    let region = Region { bbox: Rect::from_xywh(100, 50, 10, 4), mask };
    let objects = super::split_objects(&region, 16).unwrap();
    let boxes: Vec<Rect> = objects.iter().map(|o| o.bbox).collect();
    // Each box is the object's, one pixel wider all round.
    assert_eq!(boxes, vec![Rect::from_xywh(99, 49, 4, 4), Rect::from_xywh(103, 50, 5, 4), Rect::from_xywh(107, 52, 3, 3)]);
    let middle = &objects[1];
    assert_eq!(middle.mask.len(), 20);
    assert_eq!((middle.at(104, 51), middle.at(105, 52), middle.at(106, 52)), (128.0 / 255.0, 200.0 / 255.0, 200.0 / 255.0), "its own coverage");
    assert_eq!(middle.at(103, 50), 64.0 / 255.0, "the ring takes half of the pixel beside it");
    assert_eq!(middle.at(105, 51), 100.0 / 255.0, "half of the strongest neighbour");
    assert_eq!(middle.at(107, 53), 100.0 / 255.0);
    assert_eq!(objects[2].at(108, 53), 50.0 / 255.0);
    assert_eq!(objects[2].at(107, 53), 25.0 / 255.0, "the other object's pixels are not its own");
    // Past the cap, the largest objects are kept, in reading order.
    let capped = super::split_objects(&region, 2).unwrap();
    assert_eq!(capped.iter().map(|o| o.bbox).collect::<Vec<_>>(), boxes[..2].to_vec());
    // A mask that doesn't match its box is refused, not indexed past its end.
    assert!(super::split_objects(&Region { bbox: Rect::from_xywh(0, 0, 10, 10), mask: vec![255; 3] }, 4).is_err());
    assert!(super::split_objects(&Region { bbox: Rect::from_xywh(0, 0, 3, 1), mask: vec![0; 3] }, 4).unwrap().is_empty());
}
