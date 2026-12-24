//! #29237: a Fill Path on a layer with Lock Transparent Pixels mixes the colour by the fill's
//! strength alone and keeps the old alpha, as the reference application and `edit.fill` do.

use serde_json::json;

use crate::Session;

/// A 64 x 64 transparent RGB document, 8 bit, with one layer and Lock Transparent Pixels on.
/// Alpha 1 at x < 48 and alpha 128 at x >= 48; red (255,0,0) at y < 32 and blue (0,128,255) below.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 64, "mode": "rgb", "depth": 8, "background": "transparent"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    s.edit("setup", |doc, _| {
        let b = doc.bounds();
        let surf = doc.layer_mut(id).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let mut data = Vec::new();
        for y in b.y0..b.y1 {
            for x in b.x0..b.x1 {
                let alpha = if x < 48 { 1.0 } else { 128.0 / 255.0 };
                let rgb = if y < 32 { [1.0, 0.0, 0.0] } else { [0.0, 128.0 / 255.0, 1.0] };
                data.extend(photocraft_raster::from_rgba(&fmt, [rgb[0], rgb[1], rgb[2], alpha]));
            }
        }
        surf.write_region(b, &data);
        Ok(())
    })
    .unwrap();
    s.edit("lock", |doc, _| {
        doc.layer_mut(id).unwrap().locks.transparency = true;
        Ok(())
    })
    .unwrap();
    s
}

/// A square work path covering x 36..60 and y 4..60: it holds opaque pixels at x 36..48 and
/// half-transparent ones at x 48..60.
fn work_path(s: &mut Session) {
    s.execute("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": [[36, 4], [60, 4], [60, 60], [36, 60]]}]}})).unwrap();
}

fn rgba(s: &mut Session, x: i32, y: i32) -> [u32; 4] {
    let v = s.execute("document.pixel", json!({"x": x, "y": y})).unwrap();
    let a = v.as_array().unwrap_or_else(|| panic!("document.pixel: {v}"));
    let ch = |i: usize| (a[i].as_f64().unwrap() * 255.0).round() as u32;
    [ch(0), ch(1), ch(2), ch(3)]
}

fn fill(s: &mut Session, opacity: f64) {
    work_path(s);
    s.execute("path.fill", json!({"name": "work", "color": [200.0 / 255.0, 30.0 / 255.0, 30.0 / 255.0], "opacity": opacity})).unwrap();
}

#[test]
fn half_opacity_moves_the_colour_by_half_and_keeps_the_alpha() {
    // The measured table (within 1 per channel as the issue allows): (0,128,255) at alpha 128
    // becomes 100,79,142; (255,0,0) opaque becomes 227,15,15.
    for (x, y, before, want) in [(52, 48, [0u32, 128, 255, 128], [100u32, 79, 142, 128]), (40, 16, [255, 0, 0, 255], [227, 15, 15, 255])] {
        let mut s = session();
        assert_eq!(rgba(&mut s, x, y), before, "setup pixel");
        fill(&mut s, 50.0);
        let got = rgba(&mut s, x, y);
        for c in 0..3 {
            assert!((i64::from(got[c]) - i64::from(want[c])).abs() <= 1, "({x},{y}) channel {c}: got {got:?}, want {want:?} (before {before:?})");
        }
        assert_eq!(got[3], before[3], "alpha is kept");
    }
}

#[test]
fn full_opacity_gives_the_fill_colour_and_keeps_the_alpha() {
    let mut s = session();
    fill(&mut s, 100.0);
    for (x, y, alpha) in [(52, 48, 128), (40, 16, 255)] {
        let got = rgba(&mut s, x, y);
        assert_eq!(&got[..3], &[200, 30, 30], "({x},{y}) colour at 100 %");
        assert_eq!(got[3], alpha, "({x},{y}) alpha is kept");
    }
}

#[test]
fn empty_pixels_stay_empty_and_pixels_outside_the_path_are_unchanged() {
    let mut s = session();
    let outside = rgba(&mut s, 8, 48);
    let empty_outside = rgba(&mut s, 8, 8);
    fill(&mut s, 50.0);
    assert_eq!(rgba(&mut s, 8, 48), outside, "a non-empty pixel outside the path");
    assert_eq!(rgba(&mut s, 8, 8), empty_outside, "an empty pixel outside the path");
    // Empty a column inside the path; an empty pixel there stays empty.
    let mut s = session();
    let id = s.active().unwrap().active_layer.unwrap();
    s.edit("clear", |doc, _| {
        let b = photocraft_geom::Rect::new(40, 40, 44, 44);
        let surf = doc.layer_mut(id).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let data: Vec<f32> = (0..(b.width() * b.height()) as usize).flat_map(|_| photocraft_raster::from_rgba(&fmt, [0.0; 4])).collect();
        surf.write_region(b, &data);
        Ok(())
    })
    .unwrap();
    fill(&mut s, 50.0);
    assert_eq!(rgba(&mut s, 42, 42), [0, 0, 0, 0], "an empty pixel inside the path stays empty");
}

#[test]
fn without_the_lock_the_fill_still_paints_transparent_pixels_as_today() {
    // A layer without the transparency lock: the fill behaves as before (and can raise alpha).
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 64, "mode": "rgb", "depth": 8, "background": "transparent"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    work_path(&mut s);
    s.execute("path.fill", json!({"name": "work", "color": [200.0 / 255.0, 30.0 / 255.0, 30.0 / 255.0], "opacity": 100.0})).unwrap();
    let got = rgba(&mut s, 52, 48);
    assert_eq!(&got[..3], &[200, 30, 30], "opaque colour painted");
    assert_eq!(got[3], 255, "without the lock a transparent pixel becomes opaque, as before");
}
