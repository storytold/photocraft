//! #29935: Crop and Straighten Photos keeps all layers, transparency and Duplicate Image → Crop history.

use super::*;

const ID: &str = "file.automate.cropAndStraightenPhotos";

/// The measured photos: left and top edge and size before turning, degrees clockwise, colour and layer name.
const PHOTOS: [([f64; 4], f64, &str, &str); 4] = [
    ([40.0, 40.0, 200.0, 150.0], 0.0, "#c82828", "Red"),
    ([410.0, 70.0, 220.0, 160.0], 12.0, "#1e5ac8", "Blue"),
    ([140.0, 300.0, 180.0, 240.0], -25.0, "#28a03c", "Green"),
    ([560.0, 420.0, 120.0, 90.0], 3.0, "#dcc828", "Yellow"),
];

/// Paints one of [`PHOTOS`] on the active layer.
fn paint(s: &mut Session, photo: usize) {
    let ([x, y, w, h], angle, color, _) = PHOTOS[photo];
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

#[test]
fn layered_scan_keeps_all_layers_in_order_and_history() {
    let mut s = crate::session();
    s.execute("file.new", json!({"name": "scan", "width": 800, "height": 600, "resolution": 72, "background": "#f0f0f0"})).unwrap();
    for (i, (_, _, _, name)) in PHOTOS.iter().enumerate() {
        s.execute("layer.new.layer", json!({"name": name})).unwrap();
        paint(&mut s, i);
    }
    let before = s.documents()[0].doc.clone();
    let before_steps = s.documents()[0].history.past_len();

    let reply = s.execute(ID, json!({})).unwrap();
    assert_eq!(reply["photos"].as_array().unwrap().len(), 4, "{reply}");
    assert_eq!(s.documents().len(), 5);

    // Source document is untouched.
    assert_eq!(s.documents()[0].doc, before);
    assert_eq!(s.documents()[0].history.past_len(), before_steps);

    let want_names = vec!["Background", "Red", "Blue", "Green", "Yellow"];
    for (copy_idx, copy) in s.documents()[1..].iter().enumerate() {
        let names: Vec<&str> = copy.doc.layers.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, want_names, "copy {copy_idx} layers");
        assert!(copy.doc.background().is_some(), "copy {copy_idx} keeps Background");
        assert_eq!(copy.history.entries(), vec!["Duplicate Image", "Crop"], "copy {copy_idx} history");
        // Only the photo layer corresponding to this copy is opaque at the centre; the other photo layers are clear there.
        let (cx, cy) = (copy.doc.size.width as i32 / 2, copy.doc.size.height as i32 / 2);
        let opaque_photo_layers: Vec<&str> =
            copy.doc.layers[1..].iter().filter(|l| l.surface().is_some_and(|surf| surf.rgba(cx, cy)[3] > 0.9)).map(|l| l.name.as_str()).collect();
        assert_eq!(opaque_photo_layers.len(), 1, "copy {copy_idx} should show one photo layer at centre: {opaque_photo_layers:?}");
    }

    // Undoing Crop on a rotated copy restores the full 800x600 duplicate in one step.
    s.set_active(2);
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(s.documents()[2].doc.size, Size::new(800, 600));
    assert_eq!(s.documents()[2].history.past_len(), 0);
}

#[test]
fn transparent_layer_keeps_transparency_without_background() {
    let mut s = crate::session();
    s.execute("file.new", json!({"name": "cutout", "width": 800, "height": 600, "resolution": 72, "background": "transparent"})).unwrap();
    // Paint a rotated photo with a transparent hole in the middle on Layer 1.
    paint(&mut s, 1);
    s.edit("hole", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let clear = photocraft_raster::from_rgba(&surface.format(), [0.0, 0.0, 0.0, 0.0]);
        let (cx, cy) = (410 + 110, 70 + 80);
        for py in (cy - 12)..(cy + 12) {
            for px in (cx - 12)..(cx + 12) {
                surface.write_pixel(px, py, &clear);
            }
        }
        Ok(())
    })
    .unwrap();
    assert!(s.documents()[0].doc.background().is_none());
    let before = s.documents()[0].doc.clone();

    let reply = s.execute(ID, json!({})).unwrap();
    assert_eq!(reply["photos"].as_array().unwrap().len(), 1, "{reply}");
    assert_eq!(s.documents()[0].doc, before);

    let copy = &s.documents()[1];
    let names: Vec<&str> = copy.doc.layers.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, vec!["Layer 1"]);
    assert!(copy.doc.background().is_none(), "no Background should be synthesized");
    assert_eq!(copy.history.entries(), vec!["Duplicate Image", "Crop"]);

    let surf = copy.doc.layers[0].surface().unwrap();
    let (cx, cy) = (copy.doc.size.width as i32 / 2, copy.doc.size.height as i32 / 2);
    // The transparent hole at the photo's centre stays transparent, while the photo body around it is opaque blue.
    assert!(surf.rgba(cx, cy)[3] < 0.05, "centre hole must stay transparent: {:?}", surf.rgba(cx, cy));
    let body = surf.rgba(cx + 40, cy);
    assert!(body[3] > 0.95 && body[2] > 0.5, "photo body must stay opaque blue: {body:?}");
}

#[test]
fn flat_scan_keeps_background_resolution_depth_and_icc_profile() {
    let mut s = crate::session();
    s.execute("file.new", json!({"name": "flat", "width": 800, "height": 600, "resolution": 300, "depth": 16, "background": "#f0f0f0"})).unwrap();
    let profile = std::sync::Arc::new(vec![1u8, 2, 3, 4, 5, 6, 7, 8]);
    s.edit("profile", |doc, _| {
        doc.icc_profile = Some(profile.clone());
        Ok(())
    })
    .unwrap();
    paint(&mut s, 2);

    let reply = s.execute(ID, json!({})).unwrap();
    assert_eq!(reply["photos"].as_array().unwrap().len(), 1, "{reply}");

    let copy = &s.documents()[1];
    assert_eq!(copy.doc.layers.len(), 1);
    assert_eq!(copy.doc.layers[0].name, "Background");
    assert!(copy.doc.background().is_some());
    assert_eq!(copy.doc.resolution_dpi, 300.0);
    assert_eq!(copy.doc.depth, SampleType::U16);
    assert_eq!(copy.doc.icc_profile.as_ref(), Some(&profile));
    assert_eq!(copy.history.entries(), vec!["Duplicate Image", "Crop"]);
}

#[test]
fn bitmap_scan_with_a_tilted_photo_gives_one_copy() {
    let mut s = crate::session();
    s.execute("file.new", json!({"name": "bw", "width": 800, "height": 600, "resolution": 72, "mode": "bitmap", "background": "white"})).unwrap();
    // The blue photo, tilted 12°, painted black on the white scan.
    let ([x, y, w, h], angle, ..) = PHOTOS[1];
    let ((sin, cos), (cx, cy)) = (f64::to_radians(angle).sin_cos(), (x + w / 2.0, y + h / 2.0));
    s.edit("photo", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let ink = photocraft_raster::from_rgba(&surface.format(), [0.0, 0.0, 0.0, 1.0]);
        for (px, py) in (0..600).flat_map(|py| (0..800).map(move |px| (px, py))) {
            let (dx, dy) = (f64::from(px) + 0.5 - cx, f64::from(py) + 0.5 - cy);
            if (cos * dx + sin * dy).abs() < w / 2.0 && (cos * dy - sin * dx).abs() < h / 2.0 {
                surface.write_pixel(px, py, &ink);
            }
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(s.documents()[0].doc.mode, ColorMode::Bitmap);

    let reply = s.execute(ID, json!({})).unwrap();
    assert_eq!(reply["photos"].as_array().unwrap().len(), 1, "{reply}");
    assert_eq!(s.documents().len(), 2);
    let copy = &s.documents()[1];
    assert_eq!(copy.doc.mode, ColorMode::Bitmap);
    assert_eq!(copy.history.entries(), vec!["Duplicate Image", "Crop"]);
    // The photo is dark at the copy's centre.
    let (cx, cy) = (copy.doc.size.width as i32 / 2, copy.doc.size.height as i32 / 2);
    assert!(copy.doc.layers[0].surface().unwrap().rgba(cx, cy)[0] < 0.5);

    // The Crop tool's turned frame stays refused in a Bitmap document.
    s.set_active(0);
    let err = s.execute("image.crop", json!({"x": 10, "y": 10, "width": 100, "height": 80, "angle": 5})).unwrap_err();
    assert!(err.to_string().contains("Bitmap"), "{err}");
}

/// The share of the copy's pixel at `x`, `y` that is photo (0 on the scan's background, 1 in the red photo), by its green.
fn photo_share(copy: &crate::DocState, x: i32, y: i32) -> f64 {
    let g = f64::from(copy.doc.layers.last().unwrap().surface().unwrap().rgba(x, y)[1]);
    ((0.94 - g) / (0.94 - 0.16)).clamp(0.0, 1.0)
}

#[test]
fn a_turned_copy_is_centred_on_the_photo_between_pixels() {
    // A 200 x 160 photo turned 36.87° (3-4-5) about (399.8, 300.6): its centre is not on a pixel and nor is the
    // frame's origin, so a crop that rounded the origin twice would shift the photo by most of a pixel.
    let (cx, cy, w, h) = (399.8, 300.6, 200.0, 160.0);
    let (sin, cos) = (0.6, 0.8);
    let mut s = crate::session();
    s.execute("file.new", json!({"name": "scan", "width": 800, "height": 600, "resolution": 72, "background": "#f0f0f0"})).unwrap();
    s.edit("photo", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let ink = photocraft_raster::from_rgba(&surface.format(), crate::cmd::parse_hex("#c82828").unwrap());
        for (px, py) in (0..600).flat_map(|py| (0..800).map(move |px| (px, py))) {
            let (dx, dy) = (f64::from(px) + 0.5 - cx, f64::from(py) + 0.5 - cy);
            if (cos * dx + sin * dy).abs() < w / 2.0 && (cos * dy - sin * dx).abs() < h / 2.0 {
                surface.write_pixel(px, py, &ink);
            }
        }
        Ok(())
    })
    .unwrap();
    let reply = s.execute(ID, json!({})).unwrap();
    assert_eq!(reply["photos"].as_array().unwrap().len(), 1, "{reply}");

    // The photo's weight is centred in the copy, to within a fraction of a pixel.
    let copy = &s.documents()[1];
    let (size_w, size_h) = (copy.doc.size.width as i32, copy.doc.size.height as i32);
    let (mut total, mut sx, mut sy) = (0.0, 0.0, 0.0);
    for (x, y) in (0..size_h).flat_map(|y| (0..size_w).map(move |x| (x, y))) {
        let share = photo_share(copy, x, y);
        (total, sx, sy) = (total + share, sx + share * (f64::from(x) + 0.5), sy + share * (f64::from(y) + 0.5));
    }
    let (mx, my) = (sx / total - f64::from(size_w) / 2.0, sy / total - f64::from(size_h) / 2.0);
    assert!(mx.abs() < 0.3 && my.abs() < 0.3, "the photo is off centre by ({mx:.2}, {my:.2}) px");
}

#[test]
fn copies_dropping_sampler_points_do_not_report_removed_points() {
    let mut s = crate::session();
    s.execute("file.new", json!({"name": "scan", "width": 800, "height": 600, "resolution": 72, "background": "#f0f0f0"})).unwrap();
    paint(&mut s, 0);
    paint(&mut s, 1);
    // One point inside the straight photo, one inside the turned photo and one on the bare background.
    let samplers = vec![[100.0, 100.0], [520.0, 150.0], [700.0, 560.0]];
    s.active_mut().unwrap().color_samplers = samplers.clone();
    // A count from an earlier command stays as it was.
    s.samplers_removed = 2;

    let reply = s.execute(ID, json!({})).unwrap();
    assert_eq!(reply["photos"].as_array().unwrap().len(), 2, "{reply}");
    assert_eq!(s.documents().len(), 3);
    assert_eq!(s.documents()[0].color_samplers, samplers, "the scan keeps all its points");
    assert!(s.documents()[1..].iter().all(|c| c.color_samplers.len() < samplers.len()), "the copies drop the points outside their photo");
    assert_eq!(s.take_samplers_removed(), 2, "the copies' drops are not reported");
}
