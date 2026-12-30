//! #29354: the History Eraser on Indexed Color pixels restores whole source pixels.

use super::{GREEN, GREY, RED, bitmap_session, doc_pixels, indexed_session, rgb8, snapshot_pixels};
use crate::retouch_cmds::{LiveRetouch, LiveRetouchExt};
use serde_json::json;

#[test]
fn the_indexed_history_eraser_previews_and_restores_whole_pixels_from_half_opacity() {
    let cmd = "paint.historyBrush";
    let mut reference = indexed_session();
    let before = snapshot_pixels(&reference);
    let mut p = json!({"points": [[20, 40], [60, 40]], "size": 20, "hardness": 100, "snapshot": 0});
    reference.execute(cmd, p.clone()).unwrap();
    let restored = snapshot_pixels(&reference);
    assert_eq!(rgb8(&reference, 30, 40), GREY);
    assert_eq!(rgb8(&reference, 50, 40), GREEN);
    assert_eq!(rgb8(&reference, 40, 10), RED);
    assert!(restored.iter().all(|px| [GREY, GREEN, RED].contains(px)));

    p["eraseToHistory"] = json!(true);
    for (hardness, flow, opacity) in [(0, 100, 100), (100, 10, 100), (0, 1, 50), (100, 100, 49)] {
        let mut s = indexed_session();
        let steps = s.active().unwrap().history.past_len();
        p["hardness"] = json!(hardness);
        p["flow"] = json!(flow);
        p["opacity"] = json!(opacity);
        let expected = if opacity < 50 { &before } else { &restored };
        let live = LiveRetouch::begin(&s, cmd, &p).unwrap();
        assert!(&doc_pixels(&live.doc) == expected, "preview for {p}");
        s.offer_live_retouch(live).unwrap();
        s.execute(cmd, p.clone()).unwrap();
        assert!(&snapshot_pixels(&s) == expected, "commit for {p}");
        let history = &s.active().unwrap().history;
        assert_eq!(history.past_len(), steps + 1, "{p}");
        assert_eq!(history.undo_label(), Some("History Eraser"));
    }
}

#[test]
fn the_history_eraser_keeps_blending_in_bitmap_mode() {
    let mut s = bitmap_session("#ffffff");
    s.execute("paint.historyBrush", json!({"eraseToHistory": true, "points": [[20, 40]], "size": 20, "opacity": 49, "snapshot": 0})).unwrap();
    let gray = rgb8(&s, 20, 40)[0];
    assert!(gray > 0 && gray < 255, "Bitmap keeps its previous blend, got {gray}");
}

#[test]
fn the_indexed_history_eraser_preview_sizes_missing_pressure_dabs_as_the_commit_does() {
    let cmd = "paint.historyBrush";
    let params = |point: serde_json::Value| {
        json!({
            "eraseToHistory": true, "points": [point], "size": 20, "hardness": 100, "opacity": 50, "flow": 1, "snapshot": 0,
            "brush": {"pressureSize": true, "pose": {"enabled": true, "pressure": 0.5, "overridePressure": false}}
        })
    };
    // The final element says the pressure was not supplied, so Brush Pose sizes the dab.
    let missing = params(json!([30, 40, 1, 0, 0, 0, 0, 1, 0]));
    let full = params(json!([30, 40, 1]));
    let mut results = Vec::new();
    for p in [&missing, &full] {
        let mut s = indexed_session();
        let live = LiveRetouch::begin(&s, cmd, p).unwrap();
        let preview = doc_pixels(&live.doc);
        s.offer_live_retouch(live).unwrap();
        s.execute(cmd, p.clone()).unwrap();
        assert!(snapshot_pixels(&s) == preview, "preview and commit for {p}");
        results.push(preview);
    }
    assert!(results[0] != results[1], "Brush Pose pressure makes the dab smaller than a supplied full pressure");
}

/// 80 × 80 Indexed document over the table red, white, white: red on the left, then white of
/// index 1, then white of index 2, with the indices recorded as an opened palette file has them.
fn duplicate_white_session() -> crate::Session {
    use photocraft_color::{ColorMode, PixelFormat, SampleType};
    use photocraft_doc::{ColorIndices, ColorTable, Document, Size};
    let mut doc = Document::with_background("dup", Size::new(80, 80), ColorMode::Indexed, SampleType::U8, photocraft_color::Color::rgb(1.0, 0.0, 0.0));
    doc.color_table = Some(ColorTable { colors: vec![[255, 0, 0], [255, 255, 255], [255, 255, 255]], transparent: None });
    let id = doc.layers[0].id;
    let index_at = |x: i32| match x {
        ..20 => 0u8,
        20..50 => 1,
        _ => 2,
    };
    let surf = doc.layers[0].surface_mut().unwrap();
    let white = photocraft_raster::from_rgba(&surf.format(), [1.0; 4]);
    for y in 0..80 {
        for x in 20..80 {
            surf.write_pixel(x, y, &white);
        }
    }
    let bounds = photocraft_geom::Rect::new(0, 0, 80, 80);
    let indices: Vec<u8> = (0..80).flat_map(|_| (0..80).map(index_at)).collect();
    doc.color_indices = ColorIndices::new(id, doc.layers[0].surface().unwrap(), bounds, &indices);
    assert_eq!(doc.layers[0].surface().unwrap().format(), PixelFormat::RGBA8);
    let mut s = crate::session();
    s.add_document(doc, None);
    s
}

fn white_pairs(s: &crate::Session) -> [[u8; 3]; 3] {
    [10, 40, 70].map(|x| rgb8(s, x, 40))
}

#[test]
fn the_indexed_history_eraser_keeps_the_indices_of_pixels_whose_colour_it_leaves() {
    let cmd = "paint.historyBrush";
    for opacity in [49, 50] {
        let mut s = duplicate_white_session();
        // Over both whites, leaving the red alone.
        s.execute(cmd, json!({"eraseToHistory": true, "points": [[35, 40], [75, 40]], "size": 10, "opacity": opacity, "flow": 1, "snapshot": 0})).unwrap();
        assert_eq!(s.active().unwrap().history.undo_label(), Some("History Eraser"));
        s.execute("image.mode.colorTable", json!({"entries": {"2": "#00ff00"}})).unwrap();
        assert_eq!(white_pairs(&s), [RED, [255; 3], [0, 255, 0]], "opacity {opacity}: the second white keeps its own index");
    }
}

/// The blending and scattering modes' footprints differ from the recorder's: the source's indices
/// must not reach pixels through it.
#[test]
fn an_indexed_history_eraser_that_is_not_threshold_takes_no_source_index() {
    for options in [json!({"mode": "dissolve", "opacity": 50}), json!({"brush": {"buildUp": true}})] {
        let mut s = duplicate_white_session();
        s.execute("select.all", json!({})).unwrap();
        s.execute("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        let mut p = json!({"eraseToHistory": true, "points": [[35, 40], [75, 40]], "size": 10, "snapshot": 0});
        p.as_object_mut().unwrap().extend(options.as_object().unwrap().clone());
        s.execute("paint.historyBrush", p.clone()).unwrap();
        s.execute("image.mode.colorTable", json!({"entries": {"2": "#00ff00"}})).unwrap();
        assert!((0..80).all(|x| rgb8(&s, x, 40) != [0, 255, 0]), "{p}");
    }
}

#[test]
fn the_indexed_history_eraser_restores_the_indices_of_the_source() {
    let cmd = "paint.historyBrush";
    for opacity in [49, 50] {
        let mut s = duplicate_white_session();
        s.execute("select.all", json!({})).unwrap();
        s.execute("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        s.execute(cmd, json!({"eraseToHistory": true, "points": [[35, 40], [75, 40]], "size": 10, "opacity": opacity, "flow": 1, "snapshot": 0})).unwrap();
        s.execute("image.mode.colorTable", json!({"entries": {"2": "#00ff00"}})).unwrap();
        let expected = if opacity < 50 { [RED; 3] } else { [RED, [255; 3], [0, 255, 0]] };
        assert_eq!(white_pairs(&s), expected, "opacity {opacity}");
    }
}
