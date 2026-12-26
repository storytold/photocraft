//! #29937: without a photo on the scan, Crop and Straighten Photos opens one copy of the whole document.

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

fn shown(doc: &Document) -> Vec<[f32; 4]> {
    photocraft_compose::render(doc, doc.bounds()).px.clone()
}

/// The command opens one document that shows the same pixels, says that it is no photo, and leaves the source alone.
#[track_caller]
fn opens_one_copy(mut s: Session) -> Document {
    let source = s.active().unwrap().doc.clone();
    let steps = s.active().unwrap().history.past_len();
    let reply = s.execute(ID, json!({})).unwrap();
    assert_eq!((&reply["photos"], &reply["copy"]), (&json!([]), &json!({"document": 1, "width": 800, "height": 600})));
    assert_eq!(s.documents().len(), 2);
    let copy = Document::clone(&s.documents()[1].doc);
    assert!(copy.size == source.size && shown(&copy) == shown(&source));
    assert!(s.documents()[0].doc == source && s.documents()[0].history.past_len() == steps);
    copy
}

#[test]
fn a_scan_without_a_photo_is_copied_whole() {
    let mut s = blank("scan");
    assert!(opens_one_copy(blank("scan")).background().is_some());
    // Too small, and almost in the colour of the background.
    crate::tests::fill_active(&mut s, Some(Rect::new(300, 200, 340, 230)), "#c82828");
    opens_one_copy(s);
    let mut s = blank("scan");
    crate::tests::fill_active(&mut s, Some(Rect::new(300, 200, 500, 350)), "#ebebeb");
    opens_one_copy(s);
}

/// Not measured: a document without a Background keeps its transparent pixels.
#[test]
fn a_transparent_document_stays_transparent() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 600, "resolution": 72, "background": "transparent"})).unwrap();
    crate::tests::fill_active(&mut s, Some(Rect::new(300, 200, 340, 230)), "#c82828");
    let copy = opens_one_copy(s);
    assert!(copy.background().is_none() && copy.layers.len() == 1);

    let mut s = blank("scan");
    let background = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    crate::tests::fill_active(&mut s, Some(Rect::new(300, 200, 340, 230)), "#c82828");
    s.edit("hide", |doc, _| {
        doc.layer_mut(background).unwrap().visible = false;
        Ok(())
    })
    .unwrap();
    assert!(opens_one_copy(s).background().is_none(), "the Background is hidden");
}

#[test]
fn a_scan_with_a_photo_has_no_whole_copy_and_a_selection_without_one_is_refused() {
    let mut s = blank("scan");
    paint(&mut s, 0);
    let reply = s.execute(ID, json!({})).unwrap();
    assert!(reply["photos"].as_array().unwrap().len() == 1 && reply.get("copy").is_none(), "{reply}");

    let mut s = blank("scan");
    s.execute("select.rect", json!({"x": 50, "y": 50, "width": 300, "height": 300})).unwrap();
    let error = s.execute(ID, json!({})).unwrap_err().to_string();
    assert!(error.contains("no photos found") && s.documents().len() == 1, "{error}");
}
