//! #29950: after Crop and Straighten Photos the first photo is in front.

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

/// A flat scan with these of the photos.
fn scan(name: &str, photos: &[usize]) -> Session {
    let mut s = blank(name);
    for photo in photos {
        paint(&mut s, *photo);
    }
    s
}

/// The documents by name, and which one is active.
fn tabs(s: &Session) -> (Vec<&str>, Option<usize>) {
    (s.documents().iter().map(|d| d.doc.name.as_str()).collect(), s.active_index())
}

#[test]
fn the_first_new_document_is_active_and_the_order_stays() {
    for photos in [vec![0, 1, 2, 3], vec![0]] {
        let mut s = scan("scan", &photos);
        // Another document to the right of the scan.
        s.execute("file.new", json!({"name": "other", "width": 20, "height": 20})).unwrap();
        s.set_active(0);
        let reply = s.execute(ID, json!({})).unwrap();
        let (names, active) = tabs(&s);
        assert_eq!((names.len(), &names[..2], active), (2 + photos.len(), &["scan", "other"][..], Some(2)));
        let order: Vec<u64> = reply["photos"].as_array().unwrap().iter().map(|p| p["document"].as_u64().unwrap()).collect();
        assert_eq!(order, (2..2 + photos.len() as u64).collect::<Vec<_>>());
    }
}

#[test]
fn the_scan_stays_active_when_the_command_fails() {
    let mut s = scan("scan", &[1]);
    s.execute("file.new", json!({"name": "other", "width": 20, "height": 20})).unwrap();
    s.set_active(0);
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 200, "height": 60})).unwrap();
    s.execute(ID, json!({})).unwrap_err();
    assert_eq!(tabs(&s), (vec!["scan", "other"], Some(0)));
}

/// #29945: a light print beside darker ones is found on a Grayscale scan as well.
#[test]
fn every_print_of_a_scan_is_copied_in_grayscale_too() {
    for grayscale in [false, true] {
        let mut s = scan("scan", &[0, 1, 2, 3]);
        if grayscale {
            s.execute("image.mode.grayscale", json!({})).unwrap();
        }
        let reply = s.execute(ID, json!({})).unwrap();
        assert_eq!(reply["photos"].as_array().unwrap().len(), PHOTOS.len(), "grayscale: {grayscale}: {reply}");
        assert_eq!(s.documents().len(), 1 + PHOTOS.len());
    }
}
