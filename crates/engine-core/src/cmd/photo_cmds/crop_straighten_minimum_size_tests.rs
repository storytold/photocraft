//! #29942: whether Crop and Straighten Photos picks up a small photo depends on its printed size,
//! not on its share of the scan.

use super::*;

const ID: &str = "file.automate.cropAndStraightenPhotos";

/// A plain-coloured photo on a scan: centre, width, height, degrees clockwise and hex colour.
type Spec = ([f64; 2], f64, f64, f64, &'static str);

/// Builds a scan of `width` × `height` px at `dpi` ppi, filled with grey `(240, 240, 240)`, with
/// `photos` painted onto the background layer.
fn scan_with(width: u32, height: u32, dpi: f32, photos: &[Spec]) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"name": "scan", "width": width, "height": height, "resolution": dpi, "background": "#f0f0f0"})).unwrap();
    s.edit("photos", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surface.format();
        for &(center, pw, ph, angle, color) in photos {
            let ink = photocraft_raster::from_rgba(&fmt, crate::cmd::parse_hex(color).unwrap());
            let (sin, cos) = angle.to_radians().sin_cos();
            let r = pw.hypot(ph) / 2.0 + 2.0;
            let x0 = (center[0] - r).floor().max(0.0) as i32;
            let y0 = (center[1] - r).floor().max(0.0) as i32;
            let x1 = (center[0] + r).ceil().min(f64::from(width)) as i32;
            let y1 = (center[1] + r).ceil().min(f64::from(height)) as i32;
            for py in y0..y1 {
                for px in x0..x1 {
                    let (dx, dy) = (f64::from(px) + 0.5 - center[0], f64::from(py) + 0.5 - center[1]);
                    if (cos * dx + sin * dy).abs() < pw / 2.0 && (cos * dy - sin * dx).abs() < ph / 2.0 {
                        surface.write_pixel(px, py, &ink);
                    }
                }
            }
        }
        Ok(())
    })
    .unwrap();
    s
}

#[test]
fn measured_sizes_at_72_ppi() {
    for (pw, ph, expected) in [(20.0, 15.0, false), (40.0, 30.0, false), (60.0, 45.0, true), (80.0, 60.0, true), (100.0, 75.0, true)] {
        let mut s = scan_with(800, 600, 72.0, &[([400.0, 300.0], pw, ph, 0.0, "#1e5ac8")]);
        let res = s.execute(ID, json!({}));
        if expected {
            let reply = res.unwrap_or_else(|e| panic!("{pw}x{ph} @ 72 ppi should be found: {e}"));
            assert_eq!(reply["photos"].as_array().unwrap().len(), 1, "{pw}x{ph} @ 72 ppi: {reply}");
            assert_eq!(s.documents().len(), 2);
        } else {
            assert!(res.is_err(), "{pw}x{ph} @ 72 ppi should not be found, got {res:?}");
            assert_eq!(s.documents().len(), 1);
        }
    }
}

#[test]
fn measured_120x90_turned_3_degrees_across_resolutions() {
    for (dpi, expected) in [(72.0, true), (100.0, true), (150.0, true), (200.0, true), (250.0, false), (300.0, false)] {
        let mut s = scan_with(800, 600, dpi, &[([400.0, 300.0], 120.0, 90.0, 3.0, "#dcc828")]);
        let res = s.execute(ID, json!({}));
        if expected {
            let reply = res.unwrap_or_else(|e| panic!("120x90 (3 deg) @ {dpi} ppi should be found: {e}"));
            assert_eq!(reply["photos"].as_array().unwrap().len(), 1, "120x90 @ {dpi} ppi: {reply}");
            assert_eq!(s.documents().len(), 2);
        } else {
            assert!(res.is_err(), "120x90 (3 deg) @ {dpi} ppi should not be found, got {res:?}");
            assert_eq!(s.documents().len(), 1);
        }
    }
}

#[test]
fn share_of_scan_or_selection_does_not_decide() {
    // 60 x 45 px at 72 ppi is 0.0625% of a 2400 x 1800 scan (far below 1%), and must still be found.
    let mut big = scan_with(2400, 1800, 72.0, &[([1200.0, 900.0], 60.0, 45.0, 0.0, "#1e5ac8")]);
    let reply = big.execute(ID, json!({})).expect("60x45 @ 72 ppi on 2400x1800 scan");
    assert_eq!(reply["photos"].as_array().unwrap().len(), 1, "{reply}");

    // 60 x 45 px at 72 ppi is found in both a small selection and a large selection.
    for (x, y, w, h) in [(320, 240, 160, 120), (20, 20, 760, 560)] {
        let mut s = scan_with(800, 600, 72.0, &[([400.0, 300.0], 60.0, 45.0, 0.0, "#1e5ac8")]);
        s.execute("select.rect", json!({"x": x, "y": y, "width": w, "height": h})).unwrap();
        let reply = s.execute(ID, json!({})).unwrap_or_else(|e| panic!("60x45 in {w}x{h} selection: {e}"));
        assert_eq!(reply["photos"].as_array().unwrap().len(), 1, "{w}x{h} selection: {reply}");
    }

    // 40 x 30 px at 72 ppi is below the printed-size limit even in a small selection (15% of area).
    let mut small_sel = scan_with(800, 600, 72.0, &[([400.0, 300.0], 40.0, 30.0, 0.0, "#1e5ac8")]);
    small_sel.execute("select.rect", json!({"x": 350, "y": 260, "width": 100, "height": 80})).unwrap();
    assert!(small_sel.execute(ID, json!({})).is_err(), "40x30 @ 72 ppi should not be found even in a 100x80 selection");
}

#[test]
fn four_photos_at_300_ppi_omits_only_the_small_one() {
    let photos = [
        ([140.0, 115.0], 200.0, 150.0, 0.0, "#c82828"),
        ([520.0, 150.0], 220.0, 160.0, 12.0, "#1e5ac8"),
        ([230.0, 420.0], 180.0, 240.0, -25.0, "#28a03c"),
        ([620.0, 465.0], 120.0, 90.0, 3.0, "#dcc828"),
    ];
    let mut s = scan_with(800, 600, 300.0, &photos);
    let reply = s.execute(ID, json!({})).expect("the three larger photos should be copied");
    let found = reply["photos"].as_array().unwrap();
    assert_eq!(found.len(), 3, "expected 3 photos at 300 ppi (omitting 120x90): {reply}");
    assert_eq!(s.documents().len(), 4);
    for p in found {
        let w = p["width"].as_u64().unwrap();
        let h = p["height"].as_u64().unwrap();
        assert!(w.min(h) >= 140, "unexpected small photo copied: {p}");
    }
}

#[test]
fn non_positive_or_non_finite_resolution_falls_back_to_72_ppi() {
    for bad_dpi in [0.0f32, -100.0, f32::NAN, f32::INFINITY] {
        let mut s = scan_with(800, 600, 72.0, &[([400.0, 300.0], 60.0, 45.0, 0.0, "#1e5ac8")]);
        std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut()).resolution_dpi = bad_dpi;
        let reply = s.execute(ID, json!({})).unwrap_or_else(|e| panic!("60x45 with dpi={bad_dpi} should fall back to 72 ppi: {e}"));
        assert_eq!(reply["photos"].as_array().unwrap().len(), 1);

        let mut small = scan_with(800, 600, 72.0, &[([400.0, 300.0], 40.0, 30.0, 0.0, "#1e5ac8")]);
        std::sync::Arc::make_mut(small.active_mut().unwrap().doc_mut()).resolution_dpi = bad_dpi;
        assert!(small.execute(ID, json!({})).is_err(), "40x30 with dpi={bad_dpi} should not be found at fallback 72 ppi");
    }
}
