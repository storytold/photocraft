//! #27071: a clear pixel that still holds a colour (what the Eraser leaves, or a PNG stores) is not part of a layer's
//! bounds for Align, Distribute and `layer.list`, as it is not for the transform box.

use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use photocraft_engine::Session;

fn rect_layer(s: &mut Session, r: Rect) -> u64 {
    let id = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    s.execute("select.rect", json!({"x": r.x0, "y": r.y0, "width": r.width(), "height": r.height()})).unwrap();
    s.execute("edit.fill", json!({"color": "#3366cc"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    id
}

/// Erases what the active layer has inside `r`.
fn erase(s: &mut Session, r: Rect) {
    s.execute("select.rect", json!({"x": r.x0, "y": r.y0, "width": r.width(), "height": r.height()})).unwrap();
    let y = (r.y0 + r.y1) / 2;
    s.execute("paint.stroke", json!({"points": [[r.x0, y], [r.x1, y]], "size": 80, "hardness": 1.0, "erase": true})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
}

/// A 200×100 document with a layer painted over x 20..60 whose left half is erased.
fn half_erased(depth: u32) -> (Session, u64) {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 200, "height": 100, "depth": depth})).unwrap();
    let id = rect_layer(&mut s, Rect::new(20, 10, 60, 30));
    erase(&mut s, Rect::new(20, 10, 40, 30));
    let px = pixel(&s, id, 25, 20);
    assert!(px[3] == 0.0 && px[2] > 0.0, "{depth}-bit: the erased pixels keep their colour: {px:?}");
    (s, id)
}

fn pixel(s: &Session, id: u64, x: i32, y: i32) -> [f32; 4] {
    s.active().unwrap().doc.layer(LayerId(id)).unwrap().surface().unwrap().rgba(x, y)
}

fn select(s: &mut Session, ids: &[u64]) {
    s.execute("layer.select", json!({"layer": ids[0]})).unwrap();
    for id in &ids[1..] {
        s.execute("layer.select", json!({"layer": id, "mode": "toggle"})).unwrap();
    }
}

/// The bounds `layer.list` reports for a layer: `[x, y, w, h]` or null.
fn listed(s: &mut Session, id: u64) -> Value {
    let r = s.execute("layer.list", json!({"flat": true})).unwrap();
    r["layers"].as_array().unwrap().iter().find(|l| l["id"] == id).unwrap()["bounds"].clone()
}

/// The bounds `photocraft-cli info` prints for a layer.
fn inspected(s: &Session, id: u64) -> Value {
    photocraft_engine::inspect::layer(s.active().unwrap().doc.layer(LayerId(id)).unwrap())["bounds"].clone()
}

fn transform_box(s: &Session, id: u64) -> Value {
    let doc = &s.active().unwrap().doc;
    let r = photocraft_engine::transform_cmds::whole_layer_bounds(doc, doc.layer(LayerId(id)).unwrap());
    json!([r.x0, r.y0, r.width(), r.height()])
}

#[test]
fn align_lines_up_the_visible_half_and_keeps_the_hidden_colour() {
    for depth in [8, 16, 32] {
        let (mut s, a) = half_erased(depth);
        let hidden = pixel(&s, a, 25, 20);
        let b = rect_layer(&mut s, Rect::new(30, 50, 50, 70));
        select(&mut s, &[a, b]);
        s.execute("layer.align.leftEdges", json!({})).unwrap();
        assert_eq!(listed(&mut s, a), json!([30, 10, 20, 20]), "{depth}-bit: the visible half moves to the other layer's edge");
        assert_eq!(listed(&mut s, b), json!([30, 50, 20, 20]), "{depth}-bit: the leftmost visible edge stays");
        assert_eq!(pixel(&s, a, 15, 20), hidden, "{depth}-bit: the colour under the erased pixels moves along");
    }
}

#[test]
fn distribute_spaces_the_visible_half() {
    let (mut s, a) = half_erased(8);
    let left = rect_layer(&mut s, Rect::new(0, 40, 10, 50));
    let right = rect_layer(&mut s, Rect::new(100, 60, 110, 70));
    select(&mut s, &[a, left, right]);
    s.execute("layer.distribute.leftEdges", json!({})).unwrap();
    assert_eq!(listed(&mut s, a), json!([50, 10, 20, 20]));
}

#[test]
fn a_group_is_measured_by_what_its_layers_show() {
    let (mut s, a) = half_erased(8);
    let b = rect_layer(&mut s, Rect::new(30, 50, 50, 70));
    select(&mut s, &[a]);
    let group = s.execute("layer.groupLayers", json!({})).unwrap()["layer"].as_u64().unwrap();
    assert_eq!(listed(&mut s, group), json!([40, 10, 20, 20]));
    assert_eq!(listed(&mut s, group), transform_box(&s, group));
    select(&mut s, &[group, b]);
    s.execute("layer.align.leftEdges", json!({})).unwrap();
    assert_eq!(listed(&mut s, a), json!([30, 10, 20, 20]));
}

#[test]
fn a_png_with_coloured_clear_pixels_lists_the_artwork() {
    use photocraft_codecs::{ChannelLayout, EncodeOptions, Format, Image};
    let artwork = Rect::new(2, 1, 6, 5);
    let px: Vec<u8> = (0..6).flat_map(|y| (0..8).flat_map(move |x| if artwork.contains(x, y) { [0, 0, 0, 255] } else { [255, 255, 255, 0] })).collect();
    let png = photocraft_codecs::encode(&Image::from_u8(8, 6, ChannelLayout::Rgba, px).unwrap(), Format::Png, &EncodeOptions::default()).unwrap();
    let mut s = Session::new();
    photocraft_engine::file_cmds::open_bytes_as(&mut s, "clear.png", &png, None, None).unwrap();
    let id = s.active().unwrap().doc.layers[0].id.0;
    assert_eq!(pixel(&s, id, 0, 0), [1.0, 1.0, 1.0, 0.0], "the file's hidden white is kept");
    assert_eq!(listed(&mut s, id), json!([2, 1, 4, 4]));
    assert_eq!(inspected(&s, id), json!([2, 1, 4, 4]));
    assert_eq!(listed(&mut s, id), transform_box(&s, id));
}

#[test]
fn a_fully_erased_layer_is_empty() {
    let (mut s, a) = half_erased(8);
    erase(&mut s, Rect::new(40, 10, 60, 30));
    assert_eq!(listed(&mut s, a), Value::Null);
    assert_eq!(inspected(&s, a), Value::Null);
    let b = rect_layer(&mut s, Rect::new(70, 50, 90, 70));
    let c = rect_layer(&mut s, Rect::new(80, 75, 100, 95));
    select(&mut s, &[a, b, c]);
    s.execute("layer.align.leftEdges", json!({})).unwrap();
    assert_eq!(listed(&mut s, c), json!([70, 75, 20, 20]), "the empty layer gives no edge to align to");
}

#[test]
fn layer_based_slice_covers_only_the_visible_half() {
    for depth in [8, 16, 32] {
        // Creating a layer-based slice on an already half-erased layer frames only the visible half.
        let (mut s, id) = half_erased(depth);
        let created = s.execute("layer.newLayerBasedSlice", json!({"layer": id})).unwrap();
        assert_eq!(created["rect"], json!([40, 10, 20, 20]), "{depth}-bit: new layer-based slice frames the visible half");

        // An existing layer-based slice shrinks to the visible half when the layer is erased.
        let b = rect_layer(&mut s, Rect::new(80, 40, 120, 60));
        let before = s.execute("layer.newLayerBasedSlice", json!({"layer": b})).unwrap();
        assert_eq!(before["rect"], json!([80, 40, 40, 20]), "{depth}-bit: slice starts on the full rectangle");
        let slice_id = before["slice"].as_u64().unwrap() as u32;
        erase(&mut s, Rect::new(80, 40, 100, 60));
        let px = pixel(&s, b, 85, 50);
        assert!(px[3] == 0.0 && px[2] > 0.0, "{depth}-bit: erased pixels keep their colour");
        let refreshed = s.active().unwrap().doc.slices.get(slice_id).unwrap().rect;
        assert_eq!(refreshed, Rect::new(100, 40, 120, 60), "{depth}-bit: existing slice follows the visible half");
    }

    // A group's layer-based slice also excludes clear coloured pixels, and a fully erased layer is refused.
    let (mut s, a) = half_erased(8);
    select(&mut s, &[a]);
    let group = s.execute("layer.groupLayers", json!({})).unwrap()["layer"].as_u64().unwrap();
    let grouped = s.execute("layer.newLayerBasedSlice", json!({"layer": group})).unwrap();
    assert_eq!(grouped["rect"], json!([40, 10, 20, 20]), "group layer-based slice frames the visible half");

    select(&mut s, &[a]);
    erase(&mut s, Rect::new(40, 10, 60, 30));
    assert!(s.execute("layer.newLayerBasedSlice", json!({"layer": a})).is_err(), "fully erased layer has no visible pixels to slice");
}

#[test]
fn layer_comp_restores_position_of_half_erased_layer() {
    let (mut s, id) = half_erased(8);
    let hidden = pixel(&s, id, 25, 20);
    let comp = s.execute("layerComp.new", json!({"position": true, "visibility": false, "appearance": false})).unwrap()["comp"].clone();
    s.execute("layer.translate", json!({"layer": id, "dx": 35, "dy": 15})).unwrap();
    assert_eq!(listed(&mut s, id), json!([75, 25, 20, 20]));
    s.execute("layerComp.apply", json!({"comp": comp})).unwrap();
    assert_eq!(listed(&mut s, id), json!([40, 10, 20, 20]), "layer comp restores the visible pixels");
    assert_eq!(pixel(&s, id, 25, 20), hidden, "layer comp restores the hidden colour along with the layer");
}
