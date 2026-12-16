//! #7320: an Indexed Color brush stroke maps every painted pixel into the document's colour
//! table, and the live preview matches what the commit writes. Moved here with the paint code
//! when `brush_cmds` left `engine-core` for `engine-paint`.

use super::*;
use photocraft_doc::Document;

fn black_white_indexed(transparency: bool) -> Session {
    let mut s = crate::session();
    let background = if transparency { "transparent" } else { "white" };
    s.execute("file.new", json!({"width": 16, "height": 16, "background": background})).unwrap();
    paint(&mut s, |x, _| {
        if x < 2 {
            [0.0; 4]
        } else if x < 4 {
            [0.0, 0.0, 0.0, 1.0]
        } else {
            [1.0; 4]
        }
    });
    s.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "transparency": transparency, "dither": "none"})).unwrap();
    s
}

/// A white/clear row pair, no colour table yet.
fn white_and_clear() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 4, "background": "transparent"})).unwrap();
    paint(&mut s, |x, _| if x < 4 { [1.0, 1.0, 1.0, 1.0] } else { [0.0; 4] });
    s
}

fn paint(s: &mut Session, f: impl Fn(i32, i32) -> [f32; 4]) {
    s.edit("setup", |doc, active| {
        let b = doc.bounds();
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let mut data = Vec::new();
        for y in b.y0..b.y1 {
            for x in b.x0..b.x1 {
                data.extend(photocraft_raster::from_rgba(&fmt, f(x, y)));
            }
        }
        surf.write_region(b, &data);
        Ok(())
    })
    .unwrap();
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn colours(d: &Document) -> std::collections::HashSet<[u8; 3]> {
    let surf = d.layers[0].surface().unwrap();
    let mut set = std::collections::HashSet::new();
    for y in 0..d.size.height as i32 {
        for x in 0..d.size.width as i32 {
            let c = surf.rgba(x, y);
            if c[3] > 0.0 {
                set.insert([c[0], c[1], c[2]].map(|v| (v * 255.0).round() as u8));
            }
        }
    }
    set
}

#[test]
fn live_brush_preview_matches_indexed_commit() {
    let mut s = black_white_indexed(false);
    let params = json!({"points": [[4, 8], [12, 8]], "size": 7, "hardness": 0.0, "color": "#ff0000", "opacity": 0.6, "smoothing": 0.0, "seed": 1});
    let preview = crate::brush_cmds::LiveStroke::begin(&s, &params).unwrap();
    let table = doc(&s).color_table.clone().unwrap();
    assert!(colours(&preview.doc).iter().all(|c| table.colors.contains(c)), "preview off the table: {:?}", colours(&preview.doc));
    s.execute("paint.stroke", params).unwrap();
    let (live, committed) = (preview.doc.layers[0].surface().unwrap(), doc(&s).layers[0].surface().unwrap());
    for (x, y) in (0..16).flat_map(|y| (0..16).map(move |x| (x, y))) {
        assert_eq!(live.rgba(x, y), committed.rgba(x, y), "preview/commit at ({x},{y})");
    }
}

#[test]
fn pencil_auto_erase_knows_the_indexed_foreground() {
    let mut s = black_white_indexed(false);
    let pencil = json!({"points": [[8, 8]], "size": 3, "color": "#ff0000", "autoErase": true});
    s.execute("paint.pencil", pencil.clone()).unwrap();
    assert_eq!(doc(&s).layers[0].surface().unwrap().rgba(8, 8), [0.0, 0.0, 0.0, 1.0]);
    // Red painted as black, so a stroke starting there auto-erases to the (white) background.
    let preview = crate::brush_cmds::LiveStroke::begin_with(&s, "paint.pencil", &pencil).unwrap();
    assert_eq!(preview.doc.layers[0].surface().unwrap().rgba(8, 8), [1.0, 1.0, 1.0, 1.0]);
    s.execute("paint.pencil", pencil).unwrap();
    assert_eq!(doc(&s).layers[0].surface().unwrap().rgba(8, 8), [1.0, 1.0, 1.0, 1.0]);
}

#[test]
fn brush_stroke_stays_in_indexed_color_table() {
    let mut s = black_white_indexed(false);
    assert_eq!(doc(&s).color_table.as_ref().unwrap().colors, vec![[0, 0, 0], [255, 255, 255]]);
    s.execute("paint.stroke", json!({"points": [[8, 8, 1]], "size": 8, "color": "#ff0000", "opacity": 1, "flow": 1})).unwrap();
    // Red's nearest entry is black.
    assert_eq!(doc(&s).layers[0].surface().unwrap().rgba(8, 8), [0.0, 0.0, 0.0, 1.0]);
    // Soft edges and partial opacity blend, and the blends map back onto the table too.
    s.execute("paint.stroke", json!({"points": [[4, 12], [14, 12]], "size": 6, "hardness": 0.0, "color": "#808080", "opacity": 0.5})).unwrap();
    let table = doc(&s).color_table.clone().unwrap();
    assert!(colours(doc(&s)).iter().all(|c| table.colors.contains(c)), "off-table pixels: {:?}", colours(doc(&s)));
    assert_eq!(doc(&s).mode, photocraft_color::ColorMode::Indexed);
}

#[test]
fn brush_stroke_keeps_indexed_transparency_binary() {
    let mut s = black_white_indexed(true);
    let table = doc(&s).color_table.clone().unwrap();
    assert!(table.transparent.is_some());
    s.execute("paint.stroke", json!({"points": [[0, 8], [15, 8]], "size": 8, "hardness": 0.0, "color": "#ff0000", "opacity": 0.7})).unwrap();
    let d = doc(&s);
    let surf = d.layers[0].surface().unwrap();
    for (x, y) in (0..16).flat_map(|y| (0..16).map(move |x| (x, y))) {
        let a = surf.rgba(x, y)[3];
        assert!(a == 0.0 || a == 1.0, "alpha {a} at ({x},{y})");
    }
    assert!(colours(d).iter().all(|c| table.colors.contains(c)), "off-table pixels: {:?}", colours(d));
}

#[test]
fn indexed_brush_stroke_leaves_pixels_it_did_not_paint() {
    let mut s = black_white_indexed(false);
    // An off-table pixel inside the stroke's bounds but away from its dabs (Paint Bucket can
    // still leave one) is not the stroke's to remap.
    s.edit("setup", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let px = photocraft_raster::from_rgba(&surf.format(), [1.0, 0.0, 0.0, 1.0]);
        surf.write_region(Rect::new(13, 2, 14, 3), &px);
        Ok(())
    })
    .unwrap();
    s.execute("paint.stroke", json!({"points": [[2, 2], [14, 14]], "size": 2, "hardness": 1.0, "color": "#ff0000", "smoothing": 0.0})).unwrap();
    let surf = doc(&s).layers[0].surface().unwrap();
    assert_eq!(surf.rgba(13, 2), [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(surf.rgba(8, 8), [0.0, 0.0, 0.0, 1.0]);
}

#[test]
fn color_table_re_indexes_by_nearest_when_the_indices_are_gone() {
    // The recorded indices hold only while the layer has exactly the recorded tiles, so any later
    // edit sends Color Table down the nearest-colour path. An opaque white must still not take the
    // transparent entry that shares its colour (#7320, review 5941965522).
    let mut s = white_and_clear();
    s.execute("image.mode.indexedColor", json!({"dither": "none", "transparentFirst": true})).unwrap();
    let table = doc(&s).color_table.clone().unwrap();
    assert_eq!(table.transparent, Some(0));
    let id = doc(&s).layers[0].id;
    let holds_now = |s: &Session| {
        let l = &doc(s).layers[0];
        doc(s).color_indices.as_ref().is_some_and(|k| l.surface().is_some_and(|p| k.holds(id, p)))
    };
    assert!(holds_now(&s), "the conversion recorded indices");
    // A stroke drops them; the white columns are left untouched.
    s.execute("paint.stroke", json!({"points": [[6, 1]], "size": 1, "color": "#000000"})).unwrap();
    assert!(!holds_now(&s), "the stroke dropped the indices");
    s.execute("image.mode.colorTable", json!({"entries": {"1": "#123456"}})).unwrap();
    let surf = doc(&s).layers[0].surface().unwrap();
    assert_eq!(surf.rgba(1, 1), [1.0, 1.0, 1.0, 1.0], "the opaque white stays opaque");
}

#[test]
fn painting_the_transparent_entry_colour_stays_opaque() {
    // A palette whose transparent entry is index 0 black (common for palette PNG/GIF files): a
    // stroke in that colour maps to the nearest real entry and stays opaque instead of erasing.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 4, "background": "transparent"})).unwrap();
    paint(&mut s, |x, _| if x < 4 { [1.0, 0.0, 0.0, 1.0] } else { [0.0; 4] });
    s.execute("image.mode.indexedColor", json!({"palette": "custom", "paletteColors": ["#000000", "#ff0000"], "dither": "none", "transparent": 0})).unwrap();
    assert_eq!(doc(&s).color_table.as_ref().unwrap().transparent, Some(0));
    s.execute("paint.stroke", json!({"points": [[5, 1], [6, 1]], "size": 3, "color": "#000000"})).unwrap();
    let surf = doc(&s).layers[0].surface().unwrap();
    assert_eq!(surf.rgba(5, 1), [1.0, 0.0, 0.0, 1.0], "black paints as the nearest real entry, opaque");
}
