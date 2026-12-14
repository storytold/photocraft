//! #12642: `paint.blur` takes the options bar's Mode (Normal, Darken, Lighten, Hue, Saturation,
//! Color, Luminosity) and combines the blurred colour with the pixel as a paint colour would. The
//! reference is one click at Strength 100 %, a 40 px hard tip, on an 800 × 600 RGB 8-bit document:
//! black for x 0..399 and white from x 400, then red for x 0..399 and blue from x 400.

use serde_json::json;

use super::*;

const MODES: [(&str, &str); 7] = [
    ("normal", "Normal"),
    ("darken", "Darken"),
    ("lighten", "Lighten"),
    ("hue", "Hue"),
    ("saturation", "Saturation"),
    ("color", "Color"),
    ("luminosity", "Luminosity"),
];

/// The red of x 398, 399, 400 and 401; the pixels stay grey.
const BLACK_WHITE: [[i32; 4]; 7] =
    [[0, 64, 191, 255], [0, 0, 191, 255], [0, 64, 255, 255], [0, 0, 255, 255], [0, 0, 255, 255], [0, 0, 255, 255], [0, 64, 191, 255]];

const RED_BLUE: [[i32; 4]; 7] = [[255, 0, 0, 255], [255, 0, 0, 255], [255, 0, 0, 255], [255, 0, 0, 255], [255, 0, 0, 255], [255, 0, 0, 255], [255, 0, 0, 255]];
const RED_BLUE_399: [[i32; 4]; 7] =
    [[191, 0, 64, 255], [191, 0, 0, 255], [255, 0, 64, 255], [225, 1, 76, 255], [210, 19, 19, 255], [203, 12, 76, 255], [215, 1, 1, 255]];
const RED_BLUE_400: [[i32; 4]; 7] =
    [[64, 0, 191, 255], [0, 0, 191, 255], [64, 0, 255, 255], [44, 1, 132, 255], [7, 7, 198, 255], [45, 1, 134, 255], [14, 14, 255, 255]];
const RED_BLUE_401: [[i32; 4]; 7] =
    [[0, 0, 255, 255], [0, 0, 255, 255], [0, 0, 255, 255], [0, 0, 255, 255], [0, 0, 255, 255], [0, 0, 255, 255], [0, 0, 255, 255]];

/// An 800 × 600 RGB/8 document whose left half is `left` and right half `right`.
fn two_tone(left: [f32; 3], right: [f32; 3]) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 600, "depth": 8, "mode": "rgb"})).unwrap();
    s.edit("setup", |doc, active| {
        let b = doc.bounds();
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let mut data = Vec::new();
        for _y in b.y0..b.y1 {
            for x in b.x0..b.x1 {
                let c = if x < 400 { left } else { right };
                data.extend(photocraft_raster::from_rgba(&fmt, [c[0], c[1], c[2], 1.0]));
            }
        }
        surf.write_region(b, &data);
        Ok(())
    })
    .unwrap();
    s
}

fn black_white() -> Session {
    two_tone([0.0; 3], [1.0; 3])
}

fn red_blue() -> Session {
    two_tone([1.0, 0.0, 0.0], [0.0, 0.0, 1.0])
}

fn constant_rgba(color: [f32; 4], depth: u64) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 600, "depth": depth, "mode": "rgb", "background": "transparent"})).unwrap();
    s.edit("setup", |doc, active| {
        let b = doc.bounds();
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let px = photocraft_raster::from_rgba(&fmt, color);
        let mut data = Vec::with_capacity((b.width() * b.height()) as usize * px.len());
        for _ in 0..b.width() * b.height() {
            data.extend_from_slice(&px);
        }
        surf.write_region(b, &data);
        Ok(())
    })
    .unwrap();
    s
}

fn alpha_fringe() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 600, "depth": 8, "mode": "rgb", "background": "transparent"})).unwrap();
    s.edit("fringe", |doc, active| {
        let b = doc.bounds();
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let white = photocraft_raster::from_rgba(&fmt, [1.0, 1.0, 1.0, 1.0]);
        let mut data = Vec::with_capacity((b.width() * b.height()) as usize * white.len());
        for _ in 0..b.width() * b.height() {
            data.extend_from_slice(&white);
        }
        surf.write_region(b, &data);
        let low = photocraft_raster::from_rgba(&fmt, [0.0, 0.0, 0.0, 0.01]);
        surf.write_region(photocraft_geom::Rect::new(400, 300, 401, 301), &low);
        let clear = photocraft_raster::from_rgba(&fmt, [1.0, 1.0, 1.0, 0.0]);
        surf.write_region(photocraft_geom::Rect::new(396, 300, 397, 301), &clear);
        Ok(())
    })
    .unwrap();
    s
}

fn cmyk_patch() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 600, "depth": 8, "mode": "cmyk"})).unwrap();
    s.edit("setup", |doc, active| {
        let b = doc.bounds();
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let ch = surf.format().channels();
        let mut px = vec![0.0; ch];
        px[..4].copy_from_slice(&[0.25, 0.35, 0.15, 0.2]);
        if ch > 4 {
            px[4] = 1.0;
        }
        let mut data = Vec::with_capacity((b.width() * b.height()) as usize * ch);
        for _ in 0..b.width() * b.height() {
            data.extend_from_slice(&px);
        }
        surf.write_region(b, &data);
        Ok(())
    })
    .unwrap();
    s
}

fn rgba_px(s: &Session, x: i32, y: i32) -> [f32; 4] {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y)
}

fn native_px(s: &Session, x: i32, y: i32) -> Vec<f32> {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().read_region(photocraft_geom::Rect::new(x, y, x + 1, y + 1))
}

fn click(s: &mut Session, mode: Option<&str>) {
    let mut p = json!({"points": [[400, 300]], "size": 40, "hardness": 100, "strength": 100});
    if let Some(mode) = mode {
        p["mode"] = json!(mode);
    }
    s.execute("paint.blur", p).unwrap_or_else(|e| panic!("{mode:?}: {e}"));
}

fn row(s: &Session) -> [[i32; 4]; 4] {
    let d = s.active().unwrap();
    let surf = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap();
    [398, 399, 400, 401].map(|x| surf.rgba(x, 300).map(|v| (v * 255.0).round() as i32))
}

fn tolerance(mode: usize) -> i32 {
    match mode {
        0 => 1,
        1 | 2 => 2,
        _ => 4,
    }
}

fn near(got: [i32; 4], want: [i32; 4], tol: i32) -> bool {
    got.iter().zip(want).all(|(g, w)| (g - w).abs() <= tol)
}

#[test]
fn mode_takes_the_seven_names_and_refuses_anything_else() {
    let mut plain = black_white();
    click(&mut plain, None);
    let mut normal = black_white();
    click(&mut normal, Some("Normal"));
    assert_eq!(row(&normal), row(&plain), "Normal is the absent mode");
    for (name, label) in MODES {
        let mut named = black_white();
        click(&mut named, Some(name));
        let mut labelled = black_white();
        click(&mut labelled, Some(label));
        assert_eq!(row(&labelled), row(&named), "{name} and {label} are the same mode");
    }
    for bad in ["multiply", "screen", "dissolve", "clear", "bogus", ""] {
        let mut s = black_white();
        let before = row(&s);
        let steps = s.active().unwrap().history.past_len();
        let p = json!({"points": [[400, 300]], "size": 40, "hardness": 100, "strength": 100, "mode": bad});
        let err = s.execute("paint.blur", p.clone()).unwrap_err().to_string();
        assert!(err.contains("unknown mode") && err.contains("normal|darken|lighten|hue|saturation|color|luminosity"), "{bad:?}: {err}");
        assert_eq!(row(&s), before, "{bad:?}: nothing blurred");
        assert_eq!(s.active().unwrap().history.past_len(), steps, "{bad:?}: no history");
        assert!(LiveDab::begin(&s, "paint.blur", &p).is_err(), "{bad:?}: the live stroke is refused too");
    }
}

#[test]
fn a_click_matches_the_reference_rows() {
    for (i, (mode, _)) in MODES.iter().enumerate() {
        let mut s = black_white();
        click(&mut s, Some(mode));
        let got = row(&s);
        for (x, (got, want)) in (398..402).zip(got.into_iter().zip(BLACK_WHITE[i])) {
            assert!(near(got, [want, want, want, 255], tolerance(i)), "black|white {mode}, x {x}: {got:?}, the reference has {want}");
        }

        let mut s = red_blue();
        click(&mut s, Some(mode));
        let got = row(&s);
        let want = [RED_BLUE[i], RED_BLUE_399[i], RED_BLUE_400[i], RED_BLUE_401[i]];
        for (x, (got, want)) in (398..402).zip(got.into_iter().zip(want)) {
            assert!(near(got, want, tolerance(i)), "red|blue {mode}, x {x}: {got:?}, the reference has {want:?}");
        }
    }
}

#[test]
fn a_mode_and_the_absent_mode_are_the_same_tool_state() {
    let s = black_white();
    let parsed = |p: &Value| DabTool::parse(&s, "paint.blur", p, &parse_brush(&s, p, "paint.blur").unwrap().0).unwrap().0;
    let base = json!({"points": [[400, 300]], "size": 40, "hardness": 100, "strength": 100});
    let mut normal = base.clone();
    normal["mode"] = json!("normal");
    let mut darken = base.clone();
    darken["mode"] = json!("darken");
    assert_eq!(parsed(&base), parsed(&normal));
    assert_ne!(parsed(&base), parsed(&darken), "Darken is part of the tool");
    assert!(LiveDab::begin(&s, "paint.blur", &darken).is_ok());
}

#[test]
fn a_mode_keeps_normals_alpha_interpolation() {
    let mut normal = constant_rgba([1.0, 0.0, 0.0, 0.5], 8);
    click(&mut normal, Some("normal"));
    let mut darken = constant_rgba([1.0, 0.0, 0.0, 0.5], 8);
    click(&mut darken, Some("darken"));
    let n = rgba_px(&normal, 400, 300);
    let d = rgba_px(&darken, 400, 300);
    assert!((d[3] - 0.5).abs() <= 1.0 / 255.0, "Darken keeps the 50 % alpha: {d:?}");
    assert!((d[3] - n[3]).abs() < 1e-6, "Darken blurs alpha as Normal: {d:?} vs {n:?}");
    assert!(d[..3].iter().zip(&n[..3]).all(|(a, b)| (a - b).abs() < 1e-4), "Darken keeps Normal's colour on a constant patch: {d:?} vs {n:?}");
}

#[test]
fn a_mode_that_leaves_a_cmyk_patch_unchanged_keeps_its_inks() {
    let mut s = cmyk_patch();
    let before = native_px(&s, 400, 300);
    click(&mut s, Some("darken"));
    assert_eq!(native_px(&s, 400, 300), before, "Darken must not reseparate unchanged CMYK channels");
}

#[test]
fn a_mode_keeps_32_bit_highlights() {
    let mut s = constant_rgba([2.0, 0.0, 0.0, 1.0], 32);
    let before = rgba_px(&s, 400, 300);
    click(&mut s, Some("color"));
    let after = rgba_px(&s, 400, 300);
    assert!(after.iter().zip(before).all(|(a, b)| (a - b).abs() < 1e-4), "a constant 32-bit patch stays unchanged: {after:?} vs {before:?}");
}

#[test]
fn a_mode_weights_the_blend_by_destination_alpha() {
    let mut normal = alpha_fringe();
    click(&mut normal, Some("normal"));
    let n = rgba_px(&normal, 400, 300);
    let mut darken = alpha_fringe();
    click(&mut darken, Some("darken"));
    let d = rgba_px(&darken, 400, 300);
    assert!(d[0] > 0.5, "a 1 % alpha pixel must not take the full Darken result: {d:?}");
    assert!((d[0] - n[0]).abs() < 0.05, "Darken follows Normal near transparency: {d:?} vs {n:?}");
    let clear = rgba_px(&darken, 396, 300);
    assert!(clear[0] > 0.9, "a transparent pixel keeps the blurred source colour: {clear:?}");
}

#[test]
fn a_mode_keeps_an_opaque_blend_result_without_cancellation() {
    let h = 134217728.0;
    let mut s = constant_rgba([h, h, h, 1.0], 32);
    s.edit("centre", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let p = photocraft_raster::from_rgba(&surf.format(), [1.0, 1.0, 1.0, 1.0]);
        surf.write_region(photocraft_geom::Rect::new(400, 300, 401, 301), &p);
        Ok(())
    })
    .unwrap();
    click(&mut s, Some("darken"));
    let got = rgba_px(&s, 400, 300);
    assert!((got[0] - 1.0).abs() < 1e-3, "Darken keeps the opaque 1.0 centre: {got:?}");
}

#[test]
fn a_representable_rgb16_lighten_is_not_discarded_as_unchanged() {
    let v = 32768.0 / 65535.0;
    let mut s = constant_rgba([v, v, v, 1.0], 16);
    s.edit("neighbour", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let p = photocraft_raster::from_rgba(&surf.format(), [32777.0 / 65535.0, 32777.0 / 65535.0, 32777.0 / 65535.0, 1.0]);
        surf.write_region(photocraft_geom::Rect::new(399, 299, 400, 300), &p);
        Ok(())
    })
    .unwrap();
    click(&mut s, Some("lighten"));
    let got = (rgba_px(&s, 400, 300)[0] * 65535.0).round() as i32;
    assert_eq!(got, 32769, "one diagonal neighbour at 32777 must raise the centre by one level");
}
