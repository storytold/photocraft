//! #29054: with a selection, the computed palettes of Indexed Color take more of their entries from inside it.

use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

const AREA: Rect = Rect { x0: 0, y0: 0, x1: 256, y1: 128 };

/// The measured picture: red x, green 2y, blue 255 - x/2.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 256, "height": 128, "background": "white"})).unwrap();
    s.edit("picture", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let n = surface.format().channels();
        let px: Vec<f32> = (0..128)
            .flat_map(|y| (0..256).map(move |x| (x, y)))
            .flat_map(|(x, y)| [x, 2 * y, 255 - x / 2, 255].map(|v| v as f32 / 255.0).into_iter().take(n))
            .collect();
        surface.write_region(AREA, &px);
        Ok(())
    })
    .unwrap();
    s
}

fn table(s: &mut Session, palette: &str, colors: u32) -> Vec<[u8; 3]> {
    s.execute("image.mode.indexedColor", json!({"palette": palette, "colors": colors, "forced": "none", "dither": "none"})).unwrap();
    s.active().unwrap().doc.color_table.as_ref().unwrap().colors.clone()
}

fn select_corner(s: &mut Session) {
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 64, "height": 32})).unwrap();
}

/// How many entries have a colour of the selected blue corner.
fn in_corner(table: &[[u8; 3]]) -> usize {
    table.iter().filter(|[r, g, b]| *r <= 63 && *g <= 62 && *b >= 224).count()
}

#[test]
fn a_selection_gets_more_of_the_entries_and_stays() {
    for palette in ["selective", "perceptual", "adaptive"] {
        let plain = table(&mut session(), palette, 16);
        let mut s = session();
        select_corner(&mut s);
        let selection = s.active().unwrap().doc.selection.clone();
        let favoured = table(&mut s, palette, 16);
        assert_eq!((plain.len(), favoured.len()), (16, 16), "{palette}");
        assert!(in_corner(&favoured) >= in_corner(&plain) + 4, "{palette}: {favoured:?}");
        assert!(in_corner(&favoured) <= 13, "{palette}: the colours outside keep some entries: {favoured:?}");
        let doc = &s.active().unwrap().doc;
        assert_eq!(doc.selection, selection, "{palette}");
        // The whole picture is converted: the far corner has a colour of the table too.
        let far = doc.layers[0].surface().unwrap().rgba(255, 127).map(|v| (v * 255.0).round() as u8);
        assert!(favoured.contains(&[far[0], far[1], far[2]]), "{palette}");
    }
}

/// Not measured, so as without a selection: palettes that do not count colours, partly selected pixels, and everything selected.
#[test]
fn other_cases_ignore_the_selection() {
    for (palette, colors) in [("web", 256), ("uniform", 27), ("systemMac", 256)] {
        let mut s = session();
        select_corner(&mut s);
        assert_eq!(table(&mut s, palette, colors), table(&mut session(), palette, colors), "{palette}");
    }
    let plain = table(&mut session(), "selective", 16);
    let mut all = session();
    all.execute("select.all", json!({})).unwrap();
    assert_eq!(table(&mut all, "selective", 16), plain);
    let mut partly = session();
    partly
        .edit("half", |doc, _| {
            let mut half = photocraft_raster::Surface::new(photocraft_color::PixelFormat::GRAY8);
            half.fill_rect(Rect::new(0, 0, 64, 32), &[0.5]);
            doc.selection = Some(half);
            Ok(())
        })
        .unwrap();
    assert_eq!(table(&mut partly, "selective", 16), plain);
}

/// Clear pixels in the selection do not pull the table to the white they become without Transparency.
#[test]
fn clear_pixels_in_the_selection_are_not_favoured() {
    let clear = Rect::new(0, 0, 64, 128);
    let table = |selected: Option<Rect>| {
        let mut s = session();
        s.edit("clear strip", |doc, active| {
            let layer = doc.layer_mut(active.unwrap()).unwrap();
            let mut px = Vec::new();
            for y in AREA.y0..AREA.y1 {
                for x in AREA.x0..AREA.x1 {
                    let [r, g, b, _] = layer.surface().unwrap().rgba(x, y);
                    px.extend([r, g, b, if clear.contains(x, y) { 0.0 } else { 1.0 }]);
                }
            }
            let mut surface = photocraft_raster::Surface::new(photocraft_color::PixelFormat::RGBA8);
            surface.write_region(AREA, &px);
            layer.locks = Default::default();
            *layer.surface_mut().unwrap() = surface;
            Ok(())
        })
        .unwrap();
        if let Some(r) = selected {
            s.execute("select.rect", json!({"x": r.x0, "y": r.y0, "width": r.width(), "height": r.height()})).unwrap();
        }
        let params = json!({"palette": "selective", "colors": 16, "forced": "none", "dither": "none", "transparency": false});
        s.execute("image.mode.indexedColor", params).unwrap();
        s.active().unwrap().doc.color_table.as_ref().unwrap().colors.clone()
    };
    let plain = table(None);
    assert_eq!(table(Some(clear)), plain);
    assert_eq!(table(Some(AREA)), plain, "the whole picture");
    // A selection of every pixel but the clear ones still counts: they are in the table too, as white.
    assert_ne!(table(Some(Rect::new(64, 0, 256, 128))), plain);
}
