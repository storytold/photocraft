//! Export Preferences › PNG › Transparency: on (the default) Quick Export keeps transparent
//! pixels in an RGBA PNG; off it writes an opaque RGB PNG matted on white (#13784).

use serde_json::json;

use crate::Session;

/// A 4×2 document on a transparent background: (1, 0) is 50 % opaque green 0,160,0, (2, 0) is
/// opaque blue, everything else is transparent.
fn transparent_doc() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 2, "depth": 8, "background": "transparent"})).unwrap();
    s.edit("paint", |doc, active| {
        let fmt = doc.pixel_format();
        let mut l = photocraft_doc::Layer::raster("Pixels", fmt);
        let surf = l.surface_mut().unwrap();
        surf.fill_rect(photocraft_geom::Rect::new(1, 0, 2, 1), &photocraft_raster::from_rgba(&fmt, [0.0, 160.0 / 255.0, 0.0, 128.0 / 255.0]));
        surf.fill_rect(photocraft_geom::Rect::new(2, 0, 3, 1), &photocraft_raster::from_rgba(&fmt, [0.0, 0.0, 1.0, 1.0]));
        *active = Some(doc.insert_above(None, l));
        Ok(())
    })
    .unwrap();
    s
}

/// Quick Export to `path`: the PNG's IHDR colour type (2 RGB, 6 RGBA) and its pixels as RGBA8.
fn export(s: &mut Session, path: &std::path::Path) -> (u8, Vec<u8>) {
    s.execute("file.export.quickExport", json!({"path": path.to_str().unwrap()})).unwrap();
    let bytes = std::fs::read(path).unwrap();
    assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n") && &bytes[12..16] == b"IHDR", "not a PNG");
    (bytes[25], photocraft_codecs::decode(&bytes).unwrap().to_rgba8())
}

fn near(got: &[u8], want: [u8; 4]) -> bool {
    got.iter().zip(want).all(|(&g, w)| g.abs_diff(w) <= 1)
}

#[test]
fn transparency_is_on_by_default_and_for_older_preferences() {
    let s = crate::session();
    assert!(s.prefs().export.png_transparency, "PNG Transparency starts on");
    let mut old = s.prefs().to_json();
    old["export"].as_object_mut().unwrap().remove("pngTransparency");
    let restored: crate::prefs::Preferences = serde_json::from_value(old).unwrap();
    assert!(restored.export.png_transparency, "a preferences file without the key loads with Transparency on");
}

#[test]
fn transparency_off_writes_rgb_over_white_and_on_keeps_alpha() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = transparent_doc();
    let (on_type, on) = export(&mut s, &dir.path().join("on.png"));

    let r = s.execute("file.export.exportPreferences", json!({"pngTransparency": false})).unwrap();
    assert_eq!(r["values"]["pngTransparency"], false);
    let (off_type, off) = export(&mut s, &dir.path().join("off.png"));
    assert_eq!((on_type, off_type), (6, 2), "RGBA with Transparency on, RGB without alpha off");
    assert_eq!(&off[0..4], &[255, 255, 255, 255], "a transparent pixel becomes white");
    assert!(near(&off[4..8], [127, 207, 127, 255]), "50 % green over white: {:?}", &off[4..8]);
    assert_eq!(&off[8..12], &[0, 0, 255, 255], "an opaque pixel is unchanged");

    // Turning it back on writes today's RGBA output again.
    s.execute("file.export.exportPreferences", json!({"pngTransparency": true})).unwrap();
    assert_eq!(export(&mut s, &dir.path().join("on-again.png")), (on_type, on.clone()));
    assert_eq!(on[3], 0, "a transparent pixel stays transparent");
    assert!(near(&on[4..8], [0, 160, 0, 128]), "50 % green keeps its alpha: {:?}", &on[4..8]);
}

#[test]
fn opaque_png_of_untagged_rgb32_blends_in_linear_light_like_the_jpg() {
    // 50 % black on a transparent background: over white in linear light is 0.5, which the sRGB
    // transfer encodes as about 188; blending after the transfer would give 128.
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 4, "depth": 32, "background": "transparent", "profile": "none"})).unwrap();
    s.edit("paint", |doc, _| {
        let fmt = doc.pixel_format();
        let mut l = photocraft_doc::Layer::raster("Black", fmt);
        l.surface_mut().unwrap().fill_rect(doc.bounds(), &photocraft_raster::from_rgba(&fmt, [0.0, 0.0, 0.0, 0.5]));
        doc.insert_above(None, l);
        Ok(())
    })
    .unwrap();
    s.execute("file.export.exportPreferences", json!({"pngTransparency": false})).unwrap();
    let (color_type, px) = export(&mut s, &dir.path().join("opaque.png"));
    assert_eq!(color_type, 2, "an opaque RGB PNG");
    assert!(near(&px[0..4], [188, 188, 188, 255]), "blended before the sRGB transfer: {:?}", &px[0..4]);
}
