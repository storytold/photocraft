//! #29953: Crop and Straighten Photos asks for one layer when several are selected.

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

#[test]
fn several_selected_layers_are_refused_with_a_reason() {
    let (mut s, ids) = layered();
    s.execute("layer.select", json!({"layer": ids[1].0})).unwrap();
    s.execute("layer.select", json!({"layer": ids[2].0, "mode": "add"})).unwrap();
    let (doc, selected) = (s.active().unwrap().doc.clone(), s.active().unwrap().selected_layers().to_vec());
    assert_eq!(selected.len(), 2);
    assert!(s.is_enabled(ID), "the menu item stays enabled");
    let error = s.execute(ID, json!({})).unwrap_err().to_string();
    assert!(error.contains("select one layer"), "{error}");
    assert_eq!(s.documents().len(), 1);
    assert!(s.active().unwrap().doc == doc && s.active().unwrap().selected_layers() == selected);

    s.execute("layer.select", json!({"layer": ids[1].0})).unwrap();
    s.execute(ID, json!({})).expect("one layer");
    assert!(s.documents().len() > 1);
}

#[test]
fn the_refusal_leaves_a_floating_selection_as_it_is() {
    let (mut s, ids) = layered();
    s.execute("layer.select", json!({"layer": ids[2].0})).unwrap();
    s.execute("layer.select", json!({"layer": ids[1].0, "mode": "add"})).unwrap();
    s.execute("select.rect", json!({"x": 50, "y": 50, "width": 90, "height": 60})).unwrap();
    s.execute("select.float", json!({"dx": 5})).unwrap();
    let (doc, states) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
    s.execute(ID, json!({})).unwrap_err();
    let st = s.active().unwrap();
    assert!(crate::float_cmds::floating(st).is_some(), "the piece still floats");
    assert!(st.doc == doc && st.history.past_len() == states && s.documents().len() == 1);
}

/// Not measured: a layer together with a group, and a layer that is linked to another one.
#[test]
fn a_group_in_the_selection_and_a_linked_layer_run() {
    let (mut s, ids) = layered();
    s.execute("layer.select", json!({"layer": ids[1].0})).unwrap();
    s.execute("layer.groupLayers", json!({})).unwrap();
    s.execute("layer.select", json!({"layer": ids[4].0, "mode": "add"})).unwrap();
    assert_eq!(s.active().unwrap().selected_layers().len(), 2);
    s.execute(ID, json!({})).expect("a layer and a group");
    assert!(s.documents().len() > 1);

    let (mut s, ids) = layered();
    s.edit("link", |doc, _| {
        for id in &ids[3..] {
            doc.layer_mut(*id).unwrap().link_group = Some(1);
        }
        Ok(())
    })
    .unwrap();
    s.execute(ID, json!({})).expect("a linked layer");
    assert!(s.documents().len() > 1);
}
