//! Indexed Color: the transparent entry holds the matte colour, and no opaque pixel takes it (#29063).

use super::*;

/// Converts a clear pixel beside an opaque mid gray; returns the transparent entry's colour.
fn convert(matte: Option<&str>) -> [u8; 3] {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 2, "height": 1, "background": "transparent"})).unwrap();
    s.execute("tools.setColors", json!({"foreground": "#e03010", "background": "#2050c0"})).unwrap();
    s.edit("setup", |doc, active| {
        let b = doc.bounds();
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let gray = 128.0 / 255.0;
        let mut data = photocraft_raster::from_rgba(&fmt, [gray, gray, gray, 1.0]);
        data.extend(photocraft_raster::from_rgba(&fmt, [0.0; 4]));
        surf.write_region(b, &data);
        Ok(())
    })
    .unwrap();
    let mut params = json!({"palette": "web", "forced": "none", "dither": "none", "transparency": true});
    if let Some(matte) = matte {
        params["matte"] = json!(matte);
    }
    let result = s.execute("image.mode.indexedColor", params).unwrap();
    let doc = &s.active().unwrap().doc;
    let table = doc.color_table.as_ref().unwrap();
    let entry = table.colors.len() - 1;
    assert_eq!(result["transparentIndex"], json!(entry));
    assert_eq!(table.transparent.map(usize::from), Some(entry));
    let surface = doc.layers[0].surface().unwrap();
    // The web palette has no 128 gray: the opaque pixel takes its nearest web colour,
    // even when the transparent entry is an exact match.
    let opaque = surface.rgba(0, 0).map(|v| (v * 255.0).round() as u8);
    assert_eq!(opaque, [153, 153, 153, 255], "{matte:?}");
    assert_eq!(surface.rgba(1, 0)[3], 0.0, "{matte:?}");
    table.colors[entry]
}

/// A later Color Table edit, once the recorded indices no longer hold, maps an opaque pixel with
/// the opaque entries only: a gray that is exactly the matte entry stays opaque.
#[test]
fn a_color_table_edit_keeps_opaque_pixels_off_the_transparent_entry() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 2, "height": 1, "background": "transparent"})).unwrap();
    s.execute("image.mode.indexedColor", json!({"palette": "web", "forced": "none", "dither": "none", "transparency": true, "matte": "gray"})).unwrap();
    // A change other than Color Table's leaves the indices unknown.
    s.edit("setup", |doc, active| {
        let b = doc.bounds();
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let gray = 128.0 / 255.0;
        let mut data = photocraft_raster::from_rgba(&fmt, [gray, gray, gray, 1.0]);
        data.extend(photocraft_raster::from_rgba(&fmt, [0.0; 4]));
        surf.write_region(b, &data);
        Ok(())
    })
    .unwrap();
    let table = s.active().unwrap().doc.color_table.clone().unwrap();
    assert_eq!(table.colors[usize::from(table.transparent.unwrap())], [128, 128, 128]);
    s.execute("image.mode.colorTable", json!({"entries": {"0": "#010101"}})).unwrap();
    let surface = s.active().unwrap().doc.layers[0].surface().unwrap();
    let opaque = surface.rgba(0, 0).map(|v| (v * 255.0).round() as u8);
    assert_eq!(opaque, [153, 153, 153, 255]);
    assert_eq!(surface.rgba(1, 0)[3], 0.0);
}

#[test]
fn the_transparent_entry_holds_the_matte_colour() {
    for (matte, expected) in [
        (None, [255, 255, 255]),
        (Some("none"), [255, 255, 255]),
        (Some("white"), [255, 255, 255]),
        (Some("black"), [0, 0, 0]),
        (Some("gray"), [128, 128, 128]),
        (Some("netscapeGray"), [192, 192, 192]),
        (Some("#4060a0"), [64, 96, 160]),
        (Some("foreground"), [224, 48, 16]),
        (Some("background"), [32, 80, 192]),
    ] {
        assert_eq!(convert(matte), expected, "{matte:?}");
    }
}
