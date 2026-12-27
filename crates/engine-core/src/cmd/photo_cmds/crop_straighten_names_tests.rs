//! #29948: the photos that Crop and Straighten Photos cuts out are named "scan copy", "scan copy 2" and so on.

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

#[test]
fn the_copies_are_named_after_the_document_without_its_extension() {
    for (name, photos, want) in [
        ("oracle", vec![0, 1, 2], vec!["oracle copy", "oracle copy 2", "oracle copy 3"]),
        ("scan.psd", vec![0, 1], vec!["scan copy", "scan copy 2"]),
        ("scan.jpg", vec![0], vec!["scan copy"]),
        // Formats the app opens that the format registry does not list, and GIMP's two-part extension.
        ("scan.jp2", vec![0], vec!["scan copy"]),
        ("scan.krz", vec![0], vec!["scan copy"]),
        ("wall.tx", vec![0], vec!["wall copy"]),
        ("page.xcf.gz", vec![0, 1], vec!["page copy", "page copy 2"]),
        ("page.XCF.GZ", vec![0], vec!["page copy"]),
        ("page.xcfgz", vec![0], vec!["page copy"]),
        // Not extensions.
        ("Scan 1.5", vec![0], vec!["Scan 1.5 copy"]),
        ("Dr. Who", vec![0], vec!["Dr. Who copy"]),
        ("Scan.v2", vec![0], vec!["Scan.v2 copy"]),
        ("Report.draft", vec![0], vec!["Report.draft copy"]),
        // Not measured: a document that is a copy itself.
        ("scan copy 2", vec![0], vec!["scan copy 2 copy"]),
    ] {
        let mut s = scan(name, &photos);
        s.execute(ID, json!({})).unwrap();
        let names: Vec<&str> = s.documents().iter().map(|d| d.doc.name.as_str()).collect();
        assert_eq!((names[0], &names[1..]), (name, &want[..]));
    }
}
