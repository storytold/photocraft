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

/// A ring of opaque pixels around a clear hole, with clear margins, converted with a black matte:
/// the clear pixels equal the entry's colour, yet a Color Table edit that drops the transparent
/// entry leaves them clear. Pixels Color Table cleared itself still come back when it is restored.
#[test]
fn a_black_matte_entry_does_not_turn_clear_pixels_opaque() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 7, "height": 7, "background": "transparent"})).unwrap();
    s.edit("setup", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        for y in 1..6 {
            for x in 1..6 {
                if x == 1 || x == 5 || y == 1 || y == 5 {
                    let data = photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]);
                    surf.write_region(photocraft_geom::Rect::from_xywh(x, y, 1, 1), &data);
                }
            }
        }
        Ok(())
    })
    .unwrap();
    s.execute("image.mode.indexedColor", json!({"palette": "web", "forced": "none", "dither": "none", "transparency": true, "matte": "black"})).unwrap();
    let alpha = |s: &Session, x, y| s.active().unwrap().doc.layers[0].surface().unwrap().rgba(x, y)[3];
    assert_eq!(alpha(&s, 3, 3), 0.0, "the hole is clear after the conversion");
    assert_eq!(alpha(&s, 1, 1), 1.0);
    s.execute("image.mode.colorTable", json!({"table": "web", "transparent": null})).unwrap();
    assert_eq!(alpha(&s, 3, 3), 0.0, "the hole stays clear");
    assert_eq!(alpha(&s, 0, 0), 0.0, "the margin stays clear");
    assert_eq!(alpha(&s, 1, 1), 1.0);
}

/// With the recorded indices gone (a change other than Color Table's), the black entry can no longer tell the
/// pixels that were clear before from ones Color Table cleared: they stay clear.
#[test]
fn a_black_matte_entry_keeps_clear_pixels_clear_once_the_indices_are_unknown() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 7, "height": 7, "background": "transparent"})).unwrap();
    s.edit("setup", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let data = photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]);
        surf.write_region(photocraft_geom::Rect::from_xywh(1, 1, 1, 1), &data);
        Ok(())
    })
    .unwrap();
    s.execute("image.mode.indexedColor", json!({"palette": "web", "forced": "none", "dither": "none", "transparency": true, "matte": "black"})).unwrap();
    s.edit("paint", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let data = photocraft_raster::from_rgba(&fmt, [0.0, 0.0, 1.0, 1.0]);
        surf.write_region(photocraft_geom::Rect::from_xywh(5, 5, 1, 1), &data);
        Ok(())
    })
    .unwrap();
    s.execute("image.mode.colorTable", json!({"transparent": null})).unwrap();
    let alpha = |s: &Session, x, y| s.active().unwrap().doc.layers[0].surface().unwrap().rgba(x, y)[3];
    assert_eq!(alpha(&s, 3, 3), 0.0, "a clear pixel stays clear");
    assert_eq!(alpha(&s, 1, 1), 1.0);
    assert_eq!(alpha(&s, 5, 5), 1.0);
}

/// A pixel Color Table cleared itself comes back when the transparent entry is moved off its colour.
#[test]
fn pixels_color_table_cleared_come_back_when_the_entry_is_removed() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 7, "height": 7, "background": "transparent"})).unwrap();
    s.edit("setup", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let data = photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]);
        surf.write_region(photocraft_geom::Rect::from_xywh(1, 1, 1, 1), &data);
        Ok(())
    })
    .unwrap();
    s.execute("image.mode.indexedColor", json!({"palette": "web", "forced": "none", "dither": "none", "transparency": true, "matte": "black"})).unwrap();
    let alpha = |s: &Session, x, y| s.active().unwrap().doc.layers[0].surface().unwrap().rgba(x, y)[3];
    let red = s.active().unwrap().doc.color_table.as_ref().unwrap().nearest_paint([1.0, 0.0, 0.0]);
    s.execute("image.mode.colorTable", json!({"transparent": red})).unwrap();
    assert_eq!(alpha(&s, 1, 1), 0.0, "Color Table cleared the red pixel");
    assert_eq!(alpha(&s, 3, 3), 0.0);
    s.execute("image.mode.colorTable", json!({"transparent": null})).unwrap();
    assert_eq!(alpha(&s, 1, 1), 1.0, "it comes back");
    assert_eq!(alpha(&s, 3, 3), 0.0, "a pixel that was clear before stays clear");
}

/// The lost indices are saved too: a document saved after a paint stroke and reopened keeps its clear pixels clear
/// when Color Table removes a black transparent entry, as the open document does.
#[test]
fn a_black_matte_entry_keeps_clear_pixels_clear_after_a_save_and_reopen() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 7, "height": 7, "background": "transparent"})).unwrap();
    s.edit("setup", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let data = photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]);
        surf.write_region(photocraft_geom::Rect::from_xywh(1, 1, 1, 1), &data);
        Ok(())
    })
    .unwrap();
    s.execute("image.mode.indexedColor", json!({"palette": "web", "forced": "none", "dither": "none", "transparency": true, "matte": "black"})).unwrap();
    s.edit("paint", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let data = photocraft_raster::from_rgba(&fmt, [0.0, 0.0, 1.0, 1.0]);
        surf.write_region(photocraft_geom::Rect::from_xywh(5, 5, 1, 1), &data);
        Ok(())
    })
    .unwrap();
    let saved = photocraft_io::export(&s.active().unwrap().doc, "pcraft", &Default::default()).unwrap();
    let reopened = photocraft_io::import("black.pcraft", &saved.bytes).unwrap();
    assert!(reopened.document.color_indices.is_some(), "the loss of the indices is saved");
    let mut s = crate::session();
    s.add_document(reopened.document, None);
    s.execute("image.mode.colorTable", json!({"transparent": null})).unwrap();
    let alpha = |s: &Session, x, y| s.active().unwrap().doc.layers[0].surface().unwrap().rgba(x, y)[3];
    assert_eq!(alpha(&s, 3, 3), 0.0, "a clear pixel stays clear");
    assert_eq!(alpha(&s, 0, 0), 0.0, "the margin stays clear");
    assert_eq!(alpha(&s, 1, 1), 1.0);
    assert_eq!(alpha(&s, 5, 5), 1.0);
}
