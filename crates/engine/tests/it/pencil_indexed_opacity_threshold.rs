//! #17557: in Indexed Color and Bitmap documents, the Pencil's Opacity is a 50 % switch: below
//! 50 % a click or a drag changes no pixel (it still adds a "Pencil" history state); 50 % and
//! above every dab pixel gets the full colour (the table-mapped colour in Indexed, black or white
//! in Bitmap). RGB, Grayscale, CMYK and Lab documents keep today's blended opacity.

use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::{ColorTable, Document, Size};
use photocraft_engine::Session;
use serde_json::json;

const WHITE: [u8; 3] = [255, 255, 255];
const BLACK: [u8; 3] = [0, 0, 0];
const RED: [u8; 3] = [220, 30, 30];

fn rgb8(s: &Session, x: i32, y: i32) -> [u8; 3] {
    let st = s.active().unwrap();
    let p = st.doc.layers[0].surface().unwrap().rgba(x, y);
    [0, 1, 2].map(|c| (p[c].clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// The whole layer, row by row.
fn pixels(s: &Session) -> Vec<[u8; 3]> {
    let mut out = Vec::with_capacity(64 * 64);
    for y in 0..64 {
        for x in 0..64 {
            out.push(rgb8(s, x, y));
        }
    }
    out
}

fn c_rgb(c: [u8; 3]) -> Color {
    Color::rgb(f32::from(c[0]) / 255.0, f32::from(c[1]) / 255.0, f32::from(c[2]) / 255.0)
}

/// An Indexed Color document with the exact table white, black, red 220,30,30 on a white Background.
fn indexed_doc() -> Session {
    let mut s = Session::new();
    let mut doc = Document::with_background("idx", Size::new(64, 64), ColorMode::Indexed, SampleType::U8, c_rgb(WHITE));
    doc.color_table = Some(ColorTable { colors: vec![WHITE, BLACK, RED], transparent: None });
    s.add_document(doc, None);
    s
}

fn bitmap_doc() -> Session {
    let mut s = Session::new();
    s.add_document(Document::with_background("bmp", Size::new(64, 64), ColorMode::Bitmap, SampleType::U8, c_rgb(WHITE)), None);
    s
}

fn click(s: &mut Session, extra: serde_json::Value) {
    let mut p = json!({"points": [[20, 20]], "size": 9});
    if let (Some(o), Some(e)) = (p.as_object_mut(), extra.as_object()) {
        o.extend(e.clone());
    }
    s.execute("paint.pencil", p).unwrap();
}

fn click_history_is_pencil(s: &Session, steps: usize) {
    let st = s.active().unwrap();
    assert_eq!(st.history.past_len(), steps + 1, "a click adds a history state");
    assert_eq!(st.history.entries().last().map(String::as_str), Some("Pencil"));
}

/// A Pencil click at `percent` opacity (`paint.pencil` takes the fraction 0..1).
fn click_at(s: &mut Session, percent: i32) {
    click(s, json!({"opacity": percent as f32 / 100.0}));
}

#[test]
fn indexed_pencil_opacity_is_a_fifty_percent_switch() {
    // Below 50 %: nothing painted, still a "Pencil" history state.
    for op in [30, 40, 45, 48, 49] {
        let mut s = indexed_doc();
        let steps = s.active().unwrap().history.past_len();
        s.execute("tools.setColors", json!({"foreground": "#000000"})).unwrap();
        click_at(&mut s, op);
        assert_eq!(rgb8(&s, 20, 20), WHITE, "Indexed opacity {op} paints nothing");
        click_history_is_pencil(&s, steps);
    }

    // 50 % and above: solid black, the same as at 100 %.
    let mut full = indexed_doc();
    full.execute("tools.setColors", json!({"foreground": "#000000"})).unwrap();
    click_at(&mut full, 100);
    let full_px = pixels(&full);
    for op in [50, 51, 70] {
        let mut s = indexed_doc();
        s.execute("tools.setColors", json!({"foreground": "#000000"})).unwrap();
        click_at(&mut s, op);
        assert_eq!(pixels(&s), full_px, "Indexed opacity {op} paints the same as 100 %");
        assert_eq!(rgb8(&s, 20, 20), BLACK, "Indexed opacity {op}: foreground black at 50 % on white gives black");
    }

    // Each foreground first maps to its nearest table entry, then paints in full: 128,128,128 -> red.
    let mut s = indexed_doc();
    s.execute("tools.setColors", json!({"foreground": "#808080"})).unwrap();
    click_at(&mut s, 50);
    assert_eq!(rgb8(&s, 20, 20), RED, "128,128,128 maps to red 220,30,30 and paints in full");
}

#[test]
fn bitmap_pencil_opacity_is_a_fifty_percent_switch() {
    for op in [30, 49] {
        let mut s = bitmap_doc();
        let steps = s.active().unwrap().history.past_len();
        s.execute("tools.setColors", json!({"foreground": "#000000"})).unwrap();
        click_at(&mut s, op);
        assert_eq!(rgb8(&s, 20, 20), WHITE, "Bitmap opacity {op} paints nothing");
        click_history_is_pencil(&s, steps);
    }
    for op in [50, 75] {
        let mut s = bitmap_doc();
        s.execute("tools.setColors", json!({"foreground": "#000000"})).unwrap();
        click_at(&mut s, op);
        assert_eq!(rgb8(&s, 20, 20), BLACK, "Bitmap opacity {op} paints black");
    }
}

#[test]
fn a_drag_below_fifty_percent_changes_no_pixel() {
    let mut s = indexed_doc();
    s.execute("tools.setColors", json!({"foreground": "#000000"})).unwrap();
    let before = pixels(&s);
    s.execute("paint.pencil", json!({"points": [[5, 10], [30, 30], [60, 50]], "size": 9, "opacity": 0.4})).unwrap();
    assert_eq!(pixels(&s), before, "a drag at 40 % changes no pixel");
    let st = s.active().unwrap();
    assert_eq!(st.history.entries().last().map(String::as_str), Some("Pencil"));
}

#[test]
fn other_colour_modes_keep_their_blended_opacity() {
    for mode in [ColorMode::Rgb, ColorMode::Grayscale, ColorMode::Cmyk, ColorMode::Lab] {
        let mut s = Session::new();
        s.add_document(Document::with_background("m", Size::new(64, 64), mode, SampleType::U8, c_rgb(WHITE)), None);
        s.execute("tools.setColors", json!({"foreground": "#000000"})).unwrap();
        click_at(&mut s, 50);
        let v = rgb8(&s, 20, 20);
        assert!(v[0] > 40 && v[0] < 215, "{mode:?} keeps blending at 50 %: got {v:?}");
    }
}

#[test]
fn a_dissolve_tool_brush_keeps_its_dither_without_a_mode_param() {
    // The tool's own Dissolve mode (no `mode` in the command) was not measured: at 50 % it keeps
    // dissolving, leaving some of the dab unpainted.
    let mut s = indexed_doc();
    s.execute("tools.setBrush", json!({"mode": "Dissolve"})).unwrap();
    s.execute("tools.setColors", json!({"foreground": "#000000"})).unwrap();
    click_at(&mut s, 50);
    let dissolved = pixels(&s).iter().filter(|&&p| p == BLACK).count();
    let mut solid = indexed_doc();
    solid.execute("tools.setColors", json!({"foreground": "#000000"})).unwrap();
    click_at(&mut solid, 100);
    let full = pixels(&solid).iter().filter(|&&p| p == BLACK).count();
    assert!(dissolved > 0, "Dissolve paints some of the dab");
    assert!(dissolved < full, "Dissolve at 50 % leaves some of the dab unpainted: {dissolved} of {full}");
}

#[test]
fn bitmap_darken_and_lighten_stay_black_and_white() {
    // Not measured in #17557: Darken and Lighten in Bitmap keep their result, which the two-entry
    // colour table snaps to black or white.
    for (mode, base, fg, painted) in [("darken", WHITE, "#000000", BLACK), ("lighten", BLACK, "#ffffff", WHITE)] {
        let mut s = Session::new();
        s.add_document(Document::with_background("bmp", Size::new(64, 64), ColorMode::Bitmap, SampleType::U8, c_rgb(base)), None);
        s.execute("tools.setColors", json!({"foreground": fg})).unwrap();
        click(&mut s, json!({"opacity": 0.75, "mode": mode}));
        assert_eq!(rgb8(&s, 20, 20), painted, "Bitmap {mode} at 75 %");
    }
}

#[test]
fn a_feathered_selection_paints_the_same_at_fifty_as_at_one_hundred_percent() {
    // The switch decides on the Pencil's opacity, not on the selection's coverage: inside a
    // partly selected area the 50 % dab is the 100 % dab, and below 50 % still paints nothing.
    let in_feather = |percent: i32| {
        let mut s = indexed_doc();
        let doc = std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut());
        doc.selection = Some(photocraft_raster::Surface::with_default(photocraft_doc::PixelFormat::GRAY8, &[0.75]));
        s.execute("tools.setColors", json!({"foreground": "#000000"})).unwrap();
        click_at(&mut s, percent);
        pixels(&s)
    };
    let full = in_feather(100);
    assert!(full.iter().any(|&p| p != WHITE), "100 % paints inside a 75 % selection");
    assert_eq!(in_feather(50), full, "50 % paints the same as 100 % inside a 75 % selection");
    assert!(in_feather(49).iter().all(|&p| p == WHITE), "49 % paints nothing inside a 75 % selection");
}

/// The switch decides only whether a pixel is painted: which colour it gets is as for any other
/// Pencil stroke. A Darken or Lighten stroke stays inside the colour table, and a Bitmap document
/// still takes black or white from the foreground's 50 % K.
#[test]
fn the_pencil_still_paints_table_colours_and_thresholds_the_foreground() {
    for mode in ["darken", "lighten"] {
        let base = if mode == "darken" { WHITE } else { BLACK };
        let mut s = indexed_doc();
        let doc = std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut());
        let [r, g, b] = base.map(|c| f32::from(c) / 255.0);
        doc.layers[0].surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(0, 0, 64, 64), &[r, g, b, 1.0]);
        s.execute("tools.setColors", json!({"foreground": "#808080"})).unwrap();
        click(&mut s, json!({"mode": mode}));
        assert!(pixels(&s).iter().all(|p| [WHITE, BLACK, RED].contains(p)), "Indexed {mode} keeps to the table");
    }
    let mut s = bitmap_doc();
    s.execute("tools.setColors", json!({"foreground": "#949494"})).unwrap();
    click_at(&mut s, 100);
    assert_eq!(rgb8(&s, 20, 20), BLACK, "148 is black by the 50 % K rule");
}
