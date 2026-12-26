//! #29934: Crop and Straighten Photos looks for photos on the active layer and cuts them from the whole image.

use super::*;

const ID: &str = "file.automate.cropAndStraightenPhotos";

/// The measured photos: left and top edge and size before turning, degrees clockwise and colour.
const PHOTOS: [([f64; 4], f64, &str); 4] = [
    ([40.0, 40.0, 200.0, 150.0], 0.0, "#c82828"),
    ([410.0, 70.0, 220.0, 160.0], 12.0, "#1e5ac8"),
    ([140.0, 300.0, 180.0, 240.0], -25.0, "#28a03c"),
    ([560.0, 420.0, 120.0, 90.0], 3.0, "#dcc828"),
];

/// Paints one of [`PHOTOS`] on the active layer.
fn paint(s: &mut Session, photo: usize) {
    let ([x, y, w, h], angle, color) = PHOTOS[photo];
    let ((sin, cos), (cx, cy)) = (f64::to_radians(angle).sin_cos(), (x + w / 2.0, y + h / 2.0));
    s.edit("photo", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let ink = photocraft_raster::from_rgba(&surface.format(), crate::cmd::parse_hex(color).unwrap());
        for (px, py) in (0..600).flat_map(|py| (0..800).map(move |px| (px, py))) {
            let (dx, dy) = (f64::from(px) + 0.5 - cx, f64::from(py) + 0.5 - cy);
            if (cos * dx + sin * dy).abs() < w / 2.0 && (cos * dy - sin * dx).abs() < h / 2.0 {
                surface.write_pixel(px, py, &ink);
            }
        }
        Ok(())
    })
    .unwrap();
}

/// An empty scan in the measured size and grey.
fn blank(name: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"name": name, "width": 800, "height": 600, "resolution": 72, "background": "#f0f0f0"})).unwrap();
    s
}

/// All four photos on layers of their own above the Background. Returns the layers, the Background first.
fn layered() -> (Session, Vec<photocraft_doc::LayerId>) {
    let mut s = blank("scan");
    let mut ids = vec![s.active().unwrap().active_layer.unwrap()];
    for photo in 0..4 {
        s.execute("layer.new.layer", json!({})).unwrap();
        ids.push(s.active().unwrap().active_layer.unwrap());
        paint(&mut s, photo);
    }
    (s, ids)
}

/// The centres of the photos that are found with this layer active, as whole pixels.
fn found(s: &mut Session, layer: photocraft_doc::LayerId) -> Vec<[i64; 2]> {
    s.execute("layer.select", json!({"layer": layer.0})).unwrap();
    let before = s.documents().len();
    let reply = match s.execute(ID, json!({})) {
        Ok(reply) => reply,
        Err(e) => {
            assert!(e.to_string().contains("no photos found") && s.documents().len() == before, "{e}");
            return Vec::new();
        }
    };
    let centre = |f: &Value| [0, 1].map(|i| f["center"][i].as_f64().unwrap().round() as i64);
    reply["photos"].as_array().unwrap().iter().map(centre).collect()
}

fn near(a: [i64; 2], photo: usize) -> bool {
    let [x, y, w, h] = PHOTOS[photo].0;
    (a[0] as f64 - x - w / 2.0).abs() < 4.0 && (a[1] as f64 - y - h / 2.0).abs() < 4.0
}

#[test]
fn only_the_photo_of_the_active_layer_is_found() {
    for photo in [3, 0] {
        let (mut s, ids) = layered();
        // Another layer shows in the copy, although it is not searched.
        s.execute("layer.select", json!({"layer": ids[4].0})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        let [x, y, w, h] = PHOTOS[photo].0;
        let middle = Rect::from_xywh((x + w / 2.0) as i32 - 5, (y + h / 2.0) as i32 - 5, 10, 10);
        crate::tests::fill_active(&mut s, Some(middle), "#000000");
        let found = found(&mut s, ids[photo + 1]);
        assert!(found.len() == 1 && near(found[0], photo), "photo {photo}: {found:?}");
        let copy = &s.documents()[1].doc;
        let pixel = copy.layers[0].surface().unwrap().rgba(copy.size.width as i32 / 2, copy.size.height as i32 / 2);
        assert!(pixel[..3].iter().all(|v| *v < 0.02), "cut from the merged image: {pixel:?}");
    }
}

#[test]
fn a_plain_background_and_a_type_layer_have_no_photo() {
    let (mut s, ids) = layered();
    assert_eq!(found(&mut s, ids[0]), Vec::<[i64; 2]>::new());
    let (mut s, ids) = layered();
    s.execute("layer.select", json!({"layer": ids[4].0})).unwrap();
    s.execute("type.create", json!({"x": 300, "y": 300, "text": "Hi", "size": 60})).unwrap();
    let text = s.active().unwrap().active_layer.unwrap();
    assert_eq!(found(&mut s, text), Vec::<[i64; 2]>::new());
}

/// The mask of the group hides the photo of the layer in it, so there is nothing to cut out.
#[test]
fn a_photo_hidden_by_the_mask_of_a_group_is_not_found() {
    let (mut s, ids) = layered();
    s.execute("layer.select", json!({"layer": ids[1].0})).unwrap();
    s.execute("layer.groupLayers", json!({})).unwrap();
    assert_eq!(found(&mut s, ids[1]).len(), 1, "a plain group changes nothing");
    let group = s.documents()[0].doc.path_of(ids[1]).and_then(|p| s.documents()[0].doc.layer_at(&p[..1]).map(|l| l.id)).unwrap();
    s.set_active(0);
    s.execute("layer.select", json!({"layer": group.0})).unwrap();
    s.execute("layer.layerMask.hideAll", json!({})).unwrap();
    let found = found(&mut s, ids[1]);
    assert!(found.len() == 3 && !found.iter().any(|at| near(*at, 0)), "the photos of the merged image: {found:?}");
}

/// A flat scan is as before. Not measured, and also as before: a selection, a mask, effects, and a lower opacity or fill.
#[test]
fn the_other_cases_search_the_merged_image() {
    let (mut s, _) = layered();
    s.execute("layer.flattenImage", json!({})).unwrap();
    let flat = s.active().unwrap().active_layer.unwrap();
    assert_eq!(found(&mut s, flat).len(), 4);
    for (id, params) in [
        ("select.rect", json!({"x": 0, "y": 0, "width": 800, "height": 600})),
        ("layer.layerMask.revealAll", json!({})),
        ("layer.layerStyle.stroke", json!({"size": 1})),
        ("layer.setProps", json!({"opacity": 0.9})),
        ("layer.setProps", json!({"fill": 0.9})),
    ] {
        let (mut s, ids) = layered();
        s.execute("layer.select", json!({"layer": ids[4].0})).unwrap();
        s.execute(id, params.clone()).unwrap();
        assert_eq!(found(&mut s, ids[4]).len(), 4, "{id} {params}");
    }
}
