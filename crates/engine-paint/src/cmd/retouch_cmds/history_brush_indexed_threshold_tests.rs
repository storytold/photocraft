//! #17837: in Indexed Color and Bitmap documents, the History Brush works as Threshold:
//! - Hard disc (no anti-aliased rim) regardless of hardness; every Indexed colour stays in the
//!   document's colour table and every Bitmap pixel is 0 or 255.
//! - Opacity < 50 % changes no pixel (still records "History Brush"); opacity >= 50 % copies full
//!   source pixels.
//! - Flow is ignored: 1 % at opacity 100 paints full source pixels, on a click and on a drag (#27100).
//! - Bitmap Darken and Lighten compare pixel by pixel.
//! - RGB, Grayscale, CMYK and Lab documents paint as today.

use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::{ColorTable, Document, Layer, Size};
use serde_json::json;

use crate::Session;

const GREY: [u8; 3] = [153, 153, 153];
const GREEN: [u8; 3] = [51, 153, 51];
const RED: [u8; 3] = [255, 0, 0];

fn rgb8(s: &Session, x: i32, y: i32) -> [u8; 3] {
    let st = s.active().unwrap();
    let p = st.doc.layers[0].surface().unwrap().rgba(x, y);
    [0, 1, 2].map(|c| (p[c].clamp(0.0, 1.0) * 255.0).round() as u8)
}

fn c_rgb(c: [u8; 3]) -> Color {
    Color::rgb(f32::from(c[0]) / 255.0, f32::from(c[1]) / 255.0, f32::from(c[2]) / 255.0)
}

/// 80 × 80 Indexed Color document: snapshot 0 has left half `GREY` and right half `GREEN`
/// (with `GREY`, `GREEN`, `RED` in its colour table); current state is solid `RED`.
fn indexed_session() -> Session {
    let mut s = crate::session();
    let mut doc = Document::with_background("idx", Size::new(80, 80), ColorMode::Indexed, SampleType::U8, c_rgb(GREY));
    doc.color_table = Some(ColorTable { colors: vec![GREY, GREEN, RED], transparent: None });
    {
        let surf = doc.layers[0].surface_mut().unwrap();
        let px = photocraft_raster::from_rgba(&surf.format(), [f32::from(GREEN[0]) / 255.0, f32::from(GREEN[1]) / 255.0, f32::from(GREEN[2]) / 255.0, 1.0]);
        for y in 0..80 {
            for x in 40..80 {
                surf.write_pixel(x, y, &px);
            }
        }
    }
    s.add_document(doc, None);
    s.execute("select.all", json!({})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s
}

/// 80 × 80 Bitmap document: snapshot 0 has left half black and right half white; current state is
/// solid `fill_hex`.
fn bitmap_session(fill_hex: &str) -> Session {
    let mut s = crate::session();
    let mut doc = Document::with_background("bmp", Size::new(80, 80), ColorMode::Bitmap, SampleType::U8, Color::BLACK);
    {
        let surf = doc.layers[0].surface_mut().unwrap();
        let white = photocraft_raster::from_rgba(&surf.format(), [1.0, 1.0, 1.0, 1.0]);
        for y in 0..80 {
            for x in 40..80 {
                surf.write_pixel(x, y, &white);
            }
        }
    }
    s.add_document(doc, None);
    s.execute("select.all", json!({})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": fill_hex})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s
}

fn snapshot_pixels(s: &Session) -> Vec<[u8; 3]> {
    (0..80).flat_map(|y| (0..80).map(move |x| rgb8(s, x, y))).collect()
}

#[test]
fn indexed_paints_hard_disc_of_table_colours_regardless_of_hardness() {
    let table = [GREY, GREEN, RED];
    let mut hard = indexed_session();
    hard.execute("paint.historyBrush", json!({"points": [[40, 40]], "size": 40, "hardness": 100, "opacity": 100, "snapshot": 0})).unwrap();
    let mut soft = indexed_session();
    soft.execute("paint.historyBrush", json!({"points": [[40, 40]], "size": 40, "hardness": 0, "opacity": 100, "snapshot": 0})).unwrap();

    let hard_px = snapshot_pixels(&hard);
    let soft_px = snapshot_pixels(&soft);
    assert_eq!(hard_px, soft_px, "hardness 0 gives the exact same hard disc as hardness 100");

    // Every pixel is in the colour table (no blended rim), and across the edge x=40 each side takes its own source colour.
    for px in &hard_px {
        assert!(table.contains(px), "pixel {px:?} outside colour table");
    }
    assert_eq!(rgb8(&hard, 35, 40), GREY, "left of edge restores grey");
    assert_eq!(rgb8(&hard, 45, 40), GREEN, "right of edge restores green");
    assert_eq!(rgb8(&hard, 5, 5), RED, "outside dab untouched");
}

#[test]
fn indexed_and_bitmap_threshold_at_fifty_percent_opacity_and_ignore_low_flow_on_click() {
    // Indexed: opacity < 50 changes nothing (still adds "History Brush"); >= 50 copies full source.
    for op in [1, 30, 49] {
        let mut s = indexed_session();
        let before = snapshot_pixels(&s);
        let steps = s.active().unwrap().history.past_len();
        s.execute("paint.historyBrush", json!({"points": [[30, 40]], "size": 20, "hardness": 100, "opacity": op, "snapshot": 0})).unwrap();
        assert_eq!(snapshot_pixels(&s), before, "Indexed opacity {op} changes no pixel");
        let st = s.active().unwrap();
        assert_eq!(st.history.past_len(), steps + 1, "Indexed opacity {op} still adds History state");
        assert_eq!(st.history.entries().last().map(String::as_str), Some("History Brush"));
    }
    for op in [50, 51, 70, 100] {
        let mut s = indexed_session();
        s.execute("paint.historyBrush", json!({"points": [[30, 40]], "size": 20, "hardness": 0, "opacity": op, "snapshot": 0})).unwrap();
        assert_eq!(rgb8(&s, 30, 40), GREY, "Indexed opacity {op} copies full source");
    }

    // Flow 1 % at opacity 100 on a single click copies full source in Indexed and Bitmap.
    let mut idx_flow = indexed_session();
    idx_flow.execute("paint.historyBrush", json!({"points": [[30, 40]], "size": 20, "hardness": 100, "opacity": 100, "flow": 1, "snapshot": 0})).unwrap();
    assert_eq!(rgb8(&idx_flow, 30, 40), GREY, "Indexed Flow 1 % single click copies full source");

    let mut bmp_flow = bitmap_session("#ffffff");
    bmp_flow.execute("paint.historyBrush", json!({"points": [[30, 40]], "size": 20, "hardness": 100, "opacity": 100, "flow": 1, "snapshot": 0})).unwrap();
    assert_eq!(rgb8(&bmp_flow, 30, 40), [0, 0, 0], "Bitmap Flow 1 % single click copies full source");

    // Bitmap opacity 49 changes nothing; opacity 50 copies full source; only 0 and 255 written.
    let mut bmp49 = bitmap_session("#ffffff");
    let before = snapshot_pixels(&bmp49);
    let steps = bmp49.active().unwrap().history.past_len();
    bmp49.execute("paint.historyBrush", json!({"points": [[30, 40]], "size": 20, "hardness": 0, "opacity": 49, "snapshot": 0})).unwrap();
    assert_eq!(snapshot_pixels(&bmp49), before, "Bitmap opacity 49 changes no pixel");
    assert_eq!(bmp49.active().unwrap().history.past_len(), steps + 1);

    let mut bmp50 = bitmap_session("#ffffff");
    bmp50.execute("paint.historyBrush", json!({"points": [[30, 40]], "size": 20, "hardness": 0, "opacity": 50, "snapshot": 0})).unwrap();
    assert_eq!(rgb8(&bmp50, 30, 40), [0, 0, 0], "Bitmap opacity 50 copies full source");
    for px in snapshot_pixels(&bmp50) {
        assert!(px == [0, 0, 0] || px == [255, 255, 255], "Bitmap pixel {px:?} must be black or white");
    }
}

#[test]
fn bitmap_darken_and_lighten_compare_pixel_by_pixel_and_other_modes_unchanged() {
    // Darken: black source over white -> black; white source over black -> stays black.
    let mut dw = bitmap_session("#ffffff");
    dw.execute("paint.historyBrush", json!({"points": [[30, 40]], "size": 20, "hardness": 0, "opacity": 100, "mode": "Darken", "snapshot": 0})).unwrap();
    assert_eq!(rgb8(&dw, 30, 40), [0, 0, 0], "Bitmap Darken: black over white gives black");
    let mut db = bitmap_session("#000000");
    db.execute("paint.historyBrush", json!({"points": [[50, 40]], "size": 20, "hardness": 0, "opacity": 100, "mode": "Darken", "snapshot": 0})).unwrap();
    assert_eq!(rgb8(&db, 50, 40), [0, 0, 0], "Bitmap Darken: white over black stays black");

    // Lighten: white source over black -> white; black source over white -> stays white.
    let mut lb = bitmap_session("#000000");
    lb.execute("paint.historyBrush", json!({"points": [[50, 40]], "size": 20, "hardness": 0, "opacity": 100, "mode": "Lighten", "snapshot": 0})).unwrap();
    assert_eq!(rgb8(&lb, 50, 40), [255, 255, 255], "Bitmap Lighten: white over black gives white");
    let mut lw = bitmap_session("#ffffff");
    lw.execute("paint.historyBrush", json!({"points": [[30, 40]], "size": 20, "hardness": 0, "opacity": 100, "mode": "Lighten", "snapshot": 0})).unwrap();
    assert_eq!(rgb8(&lw, 30, 40), [255, 255, 255], "Bitmap Lighten: black over white stays white");

    // RGB, Grayscale, CMYK and Lab still blend smoothly at opacity 49 %.
    for mode in [ColorMode::Rgb, ColorMode::Grayscale, ColorMode::Cmyk, ColorMode::Lab] {
        let mut s = crate::session();
        s.add_document(Document::with_background("m", Size::new(64, 64), mode, SampleType::U8, Color::BLACK), None);
        s.execute("select.all", json!({})).unwrap();
        s.execute("edit.fill", json!({"contents": "color", "color": "#ffffff"})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        s.execute("paint.historyBrush", json!({"points": [[32, 32]], "size": 20, "hardness": 0, "opacity": 49, "snapshot": 0})).unwrap();
        let mid = rgb8(&s, 32, 32)[0];
        assert!(mid > 10 && mid < 245, "{mode:?} keeps blending at opacity 49 %: got {mid}");
    }
}

#[test]
fn a_low_flow_drag_paints_what_a_full_flow_drag_paints() {
    // #27100: Flow is ignored on a drag as on a click, so no blend of the old and the source
    // colour is left outside the colour table, and no grey in a Bitmap document.
    let sessions: [NamedSession; 2] = [("Indexed", indexed_session), ("Bitmap", || bitmap_session("#ffffff"))];
    for (name, session) in sessions {
        let drag = |flow: i32, opacity: i32| {
            let mut s = session();
            let p = json!({"points": [[20, 40], [60, 44]], "size": 20, "hardness": 0, "opacity": opacity, "flow": flow, "snapshot": 0});
            s.execute("paint.historyBrush", p).unwrap();
            assert_eq!(s.active().unwrap().history.entries().last().map(String::as_str), Some("History Brush"));
            snapshot_pixels(&s)
        };
        let untouched = snapshot_pixels(&session());
        let full = drag(100, 100);
        assert_ne!(full, untouched, "{name}: the full-Flow drag paints");
        for flow in [1, 10, 50] {
            assert_eq!(drag(flow, 100), full, "{name}: a Flow {flow} % drag paints whole source pixels");
            assert_eq!(drag(flow, 50), full, "{name}: also at opacity 50, Flow {flow} %");
            assert_eq!(drag(flow, 49), untouched, "{name}: opacity 49 paints nothing at Flow {flow} %");
        }
    }
}

#[test]
fn indexed_live_stroke_is_not_committed_over_the_threshold() {
    use crate::retouch_cmds::{LiveRetouch, LiveRetouchExt};
    // The live preview blends at opacity 49; the committed stroke must still change nothing.
    let mut s = indexed_session();
    let before = snapshot_pixels(&s);
    let p = json!({"points": [[30, 40], [34, 40]], "size": 20, "hardness": 100, "opacity": 49, "snapshot": 0});
    let live = LiveRetouch::begin(&s, "paint.historyBrush", &p).unwrap();
    s.offer_live_retouch(live).unwrap();
    s.execute("paint.historyBrush", p).unwrap();
    assert_eq!(snapshot_pixels(&s), before, "Indexed opacity 49 drag changes no pixel, live or not");
}

#[test]
fn indexed_threshold_keeps_locked_partial_alpha() {
    // A layer pixel at partial alpha (as a low-flow drag can leave it) keeps that alpha under Lock
    // Transparent Pixels, even though the colour table has a transparent entry.
    let mut s = crate::session();
    let mut doc = Document::with_background("idx", Size::new(80, 80), ColorMode::Indexed, SampleType::U8, c_rgb(GREY));
    doc.color_table = Some(ColorTable { colors: vec![GREY, GREEN, RED, [0, 0, 0]], transparent: Some(3) });
    // New Layer is refused in Indexed Color, so the document comes with its layer "Top".
    let top = Layer::raster("Top", doc.pixel_format());
    let top_id = top.id;
    doc.layers.push(top);
    s.add_document(doc, None);
    assert_eq!(s.active().unwrap().active_layer, Some(top_id), "Top is the active layer");
    s.execute("select.all", json!({})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#339933"})).unwrap();
    // The Fill state: the later direct write below lands in the Deselect state.
    let green_state = s.active().unwrap().history.past_len();
    s.execute("select.deselect", json!({})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    {
        let st = s.active_mut().unwrap();
        let doc = std::sync::Arc::make_mut(st.doc_mut());
        let surf = doc.layer_mut(id).unwrap().surface_mut().unwrap();
        let px = photocraft_raster::from_rgba(&surf.format(), [1.0, 0.0, 0.0, 0.25]);
        for y in 0..80 {
            for x in 0..80 {
                surf.write_pixel(x, y, &px);
            }
        }
        // The lock commands are greyed in Indexed Color (#21686), so the lock is set directly.
        doc.layer_mut(id).unwrap().locks.transparency = true;
    }
    s.execute("paint.historyBrush", json!({"points": [[40, 40]], "size": 20, "hardness": 100, "opacity": 100, "state": green_state})).unwrap();
    let px = s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().rgba(40, 40);
    assert!(px[0] < 0.5 && px[1] > 0.5, "the click painted the green source, got {px:?}");
    assert!((px[3] - 0.25).abs() < 0.01, "locked partial alpha kept, got {px:?}");
}

/// A colour mode's name and the fixture that opens a document in it.
type NamedSession = (&'static str, fn() -> Session);

/// Every pixel of layer 0 of `doc`, as `snapshot_pixels` reads the session.
fn doc_pixels(doc: &Document) -> Vec<[u8; 3]> {
    let surf = doc.layers[0].surface().unwrap();
    (0..80)
        .flat_map(|y| (0..80).map(move |x| (x, y)))
        .map(|(x, y)| {
            let p = surf.rgba(x, y);
            [0, 1, 2].map(|c| (p[c].clamp(0.0, 1.0) * 255.0).round() as u8)
        })
        .collect()
}

#[test]
fn threshold_live_preview_shows_what_is_committed() {
    // #20096: the live preview of a Threshold stroke (a click or a drag, at any Flow) paints the
    // same hard, all-or-nothing pixels the command commits.
    use crate::retouch_cmds::LiveRetouch;
    let strokes = [
        json!({"points": [[30, 40], [50, 44]], "size": 20, "hardness": 0, "opacity": 70, "snapshot": 0}),
        json!({"points": [[30, 40], [50, 44]], "size": 20, "hardness": 0, "opacity": 40, "snapshot": 0}),
        json!({"points": [[40, 40]], "size": 20, "hardness": 0, "opacity": 100, "flow": 10, "snapshot": 0}),
        json!({"points": [[30, 40], [50, 44]], "size": 20, "hardness": 0, "opacity": 100, "flow": 1, "snapshot": 0}),
        json!({"points": [[30, 40], [50, 44]], "size": 20, "hardness": 100, "opacity": 49, "flow": 50, "snapshot": 0}),
    ];
    let sessions: [NamedSession; 2] = [("Indexed", indexed_session), ("Bitmap", || bitmap_session("#ffffff"))];
    for (name, session) in sessions {
        for p in &strokes {
            let mut s = session();
            let live = LiveRetouch::begin(&s, "paint.historyBrush", p).unwrap();
            let preview = doc_pixels(&live.doc);
            s.execute("paint.historyBrush", p.clone()).unwrap();
            assert_eq!(preview, snapshot_pixels(&s), "{name} preview matches the commit for {p}");
        }
    }
}

#[path = "history_eraser_indexed_threshold_tests.rs"]
mod history_eraser_indexed_threshold_tests;
