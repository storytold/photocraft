//! #17703: the Eraser in a Bitmap document changes a pixel fully or not at all: inside the tip's
//! diameter and at least 50 % `opacity × selection level`, with no soft or anti-aliased edge
//! (Brush and Pencil modes). RGB, Grayscale, CMYK and Lab documents keep today's blending.

use photocraft_color::{Color, ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, Size};
use photocraft_engine::Session;
use photocraft_engine::brush_cmds::LiveStrokeExt;
use photocraft_raster::Surface;
use serde_json::json;

fn black_bitmap(w: u32, h: u32) -> Session {
    let mut s = Session::new();
    let doc = Document::with_background("bmp", Size::new(w, h), ColorMode::Bitmap, SampleType::U8, Color::rgb(0.0, 0.0, 0.0));
    s.add_document(doc, None);
    s.execute("tools.setColors", json!({"foreground": "#000000", "background": "#ffffff"})).unwrap();
    s
}

fn gray8(s: &Session, x: i32, y: i32) -> u8 {
    let st = s.active().unwrap();
    let p = st.doc.layers[0].surface().unwrap().rgba(x, y);
    (p[0].clamp(0.0, 1.0) * 255.0).round() as u8
}

fn row_values(s: &Session, x0: i32, x1: i32, y: i32) -> Vec<u8> {
    (x0..x1).map(|x| gray8(s, x, y)).collect()
}

fn col_values(s: &Session, x: i32, y0: i32, y1: i32) -> Vec<u8> {
    (y0..y1).map(|y| gray8(s, x, y)).collect()
}

#[test]
fn bitmap_eraser_has_hard_edges_and_ignores_hardness_and_flow() {
    // 40 px, hardness 0 along y = 200 on black: full 40 px white, no values other than 0 and 255.
    let mut s = black_bitmap(400, 300);
    s.execute("paint.stroke", json!({"points": [[80, 200], [320, 200]], "erase": true, "size": 40, "hardness": 0.0, "opacity": 1.0})).unwrap();
    let col = col_values(&s, 200, 150, 250);
    assert!(col.iter().all(|&v| v == 0 || v == 255), "40 px hardness 0 must write only 0 or 255: {col:?}");
    let white_ys: Vec<i32> = (150..250).filter(|&y| gray8(&s, 200, y) == 255).collect();
    assert_eq!(white_ys.len(), 40, "40 px hardness 0 stroke must be 40 px wide, got {:?}", white_ys);
    assert_eq!(*white_ys.last().unwrap() - *white_ys.first().unwrap() + 1, 40, "white band must be contiguous");

    // 13 px hard tip along y = 100: 13 px wide, aliased edge, only 0 and 255.
    let mut s = black_bitmap(200, 200);
    s.execute("paint.stroke", json!({"points": [[40, 100], [160, 100]], "erase": true, "size": 13, "hardness": 1.0, "opacity": 1.0})).unwrap();
    let col = col_values(&s, 100, 80, 120);
    assert!(col.iter().all(|&v| v == 0 || v == 255), "13 px hard tip must write only 0 or 255: {col:?}");
    let white_ys: Vec<i32> = (80..120).filter(|&y| gray8(&s, 100, y) == 255).collect();
    assert_eq!(white_ys.len(), 13, "13 px tip must be 13 px wide, got {:?}", white_ys);

    // Flow 1 % on a normal stroke still turns covered pixels fully white.
    let mut s = black_bitmap(200, 100);
    s.execute("paint.stroke", json!({"points": [[40, 50], [160, 50]], "erase": true, "size": 13, "hardness": 1.0, "opacity": 1.0, "flow": 0.01})).unwrap();
    assert_eq!(gray8(&s, 100, 50), 255, "Flow 1 % paints fully white");
    let col = col_values(&s, 100, 30, 70);
    assert!(col.iter().all(|&v| v == 0 || v == 255), "Flow 1 % writes only 0 or 255: {col:?}");
}

#[test]
fn bitmap_eraser_opacity_is_a_fifty_percent_switch() {
    for cmd in ["paint.stroke", "paint.pencil"] {
        let mut full = black_bitmap(128, 128);
        full.execute(cmd, json!({"points": [[30, 64], [90, 64]], "erase": true, "size": 13, "hardness": 0.0, "opacity": 1.0})).unwrap();
        let full_col = col_values(&full, 60, 40, 90);
        assert!(full_col.contains(&255), "{cmd} at 100 % erases to white");

        let mut half = black_bitmap(128, 128);
        half.execute(cmd, json!({"points": [[30, 64], [90, 64]], "erase": true, "size": 13, "hardness": 0.0, "opacity": 0.5})).unwrap();
        assert_eq!(col_values(&half, 60, 40, 90), full_col, "{cmd} at 50 % matches 100 %");

        for pct in [49, 45, 40, 30, 10] {
            let mut s = black_bitmap(128, 128);
            let steps = s.active().unwrap().history.past_len();
            s.execute(cmd, json!({"points": [[30, 64], [90, 64]], "erase": true, "size": 13, "hardness": 0.0, "opacity": pct as f32 / 100.0})).unwrap();
            let col = col_values(&s, 60, 40, 90);
            assert!(col.iter().all(|&v| v == 0), "{cmd} at {pct} % changes no pixel: {col:?}");
            let st = s.active().unwrap();
            assert_eq!(st.history.past_len(), steps + 1, "{cmd} at {pct} % still records a history state");
            assert_eq!(st.history.entries().last().map(String::as_str), Some("Eraser"));
        }
    }
}

#[test]
fn bitmap_eraser_thresholds_opacity_times_selection_level() {
    // Real feathered rectangle (x 200-400, Feather 10 px): every pixel along the stroke is white
    // iff opacity * selection >= 0.5, and black otherwise, with no grey values.
    for (opacity, min_sel_level) in [(1.0_f32, 128_u8), (0.7_f32, 183_u8)] {
        let mut s = black_bitmap(500, 200);
        s.execute("select.rect", json!({"x": 200, "y": 40, "width": 200, "height": 120, "feather": 10.0})).unwrap();
        let sel_levels: Vec<u8> = {
            let sel = s.active().unwrap().doc.selection.as_ref().unwrap();
            (180..230).map(|x| (sel.rgba(x, 100)[0].clamp(0.0, 1.0) * 255.0).round() as u8).collect()
        };
        s.execute("paint.stroke", json!({"points": [[180, 100], [230, 100]], "erase": true, "size": 13, "hardness": 1.0, "opacity": opacity})).unwrap();
        let out = row_values(&s, 180, 230, 100);
        assert!(out.iter().all(|&v| v == 0 || v == 255), "opacity {opacity}: must write only 0 or 255: {out:?}");
        for (i, (&lvl, &px)) in sel_levels.iter().zip(&out).enumerate() {
            let expected = if opacity * (f32::from(lvl) / 255.0) >= 0.5 { 255 } else { 0 };
            assert_eq!(px, expected, "opacity {opacity} x={} sel={lvl} (cutoff ~{min_sel_level})", 180 + i);
        }
        assert!(out.contains(&0) && out.contains(&255), "feathered edge must straddle the threshold at opacity {opacity}");
    }

    // Exact measured boundary selection levels from the specification:
    // Opacity 100 %: level 132 -> white, level 123 -> black.
    // Opacity 70 %:  level 187 -> white, level 179 -> black.
    let make_sel_doc = |levels: &[(i32, u8)]| {
        let mut s = Session::new();
        let mut doc = Document::with_background("bmp", Size::new(64, 64), ColorMode::Bitmap, SampleType::U8, Color::rgb(0.0, 0.0, 0.0));
        let mut sel = Surface::new(PixelFormat::GRAY8);
        for &(x, lvl) in levels {
            let v = f32::from(lvl) / 255.0;
            for y in 20..44 {
                sel.write_pixel(x, y, &[v]);
            }
        }
        doc.selection = Some(sel);
        s.add_document(doc, None);
        s.execute("tools.setColors", json!({"foreground": "#000000", "background": "#ffffff"})).unwrap();
        s
    };

    let mut s100 = make_sel_doc(&[(20, 123), (25, 132)]);
    s100.execute("paint.stroke", json!({"points": [[15, 32], [35, 32]], "erase": true, "size": 13, "opacity": 1.0})).unwrap();
    assert_eq!(gray8(&s100, 20, 32), 0, "Opacity 100 %, selection 123 stays black");
    assert_eq!(gray8(&s100, 25, 32), 255, "Opacity 100 %, selection 132 turns white");

    let mut s70 = make_sel_doc(&[(20, 179), (25, 187)]);
    s70.execute("paint.stroke", json!({"points": [[15, 32], [35, 32]], "erase": true, "size": 13, "opacity": 0.7})).unwrap();
    assert_eq!(gray8(&s70, 20, 32), 0, "Opacity 70 %, selection 179 stays black");
    assert_eq!(gray8(&s70, 25, 32), 255, "Opacity 70 %, selection 187 turns white");
}

#[test]
fn other_colour_modes_keep_blending() {
    for mode in [ColorMode::Rgb, ColorMode::Grayscale, ColorMode::Cmyk, ColorMode::Lab] {
        let mut s = Session::new();
        let doc = Document::with_background("m", Size::new(64, 64), mode, SampleType::U8, Color::rgb(0.0, 0.0, 0.0));
        s.add_document(doc, None);
        s.execute("tools.setColors", json!({"foreground": "#000000", "background": "#ffffff"})).unwrap();
        s.execute("paint.stroke", json!({"points": [[20, 32], [44, 32]], "erase": true, "size": 13, "hardness": 0.0, "opacity": 0.4})).unwrap();
        let v = gray8(&s, 32, 32);
        assert!(v > 20 && v < 235, "{mode:?} must keep blending at 40 % opacity: got {v}");
    }
}

#[test]
fn bitmap_eraser_low_flow_click_keeps_todays_blend() {
    // A single-point click below 50 % flow was not measured (#17703): it keeps today's blended
    // erase instead of the switch, so the covered pixels do not turn fully white.
    let click = json!({"points": [[50, 50]], "erase": true, "size": 13, "hardness": 1.0, "opacity": 1.0, "flow": 0.01, "seed": 7});
    let mut s = black_bitmap(100, 100);
    s.execute("paint.stroke", click.clone()).unwrap();
    let headless = gray8(&s, 50, 50);
    assert!(headless < 128, "a 1 % flow click blends instead of switching to white: got {headless}");

    // The same click drawn live first: the commit renders it as above, not the preview's switch.
    let mut s = black_bitmap(100, 100);
    let live = photocraft_engine::brush_cmds::LiveStroke::begin(&s, &click).unwrap();
    s.offer_live_stroke(live).unwrap();
    s.execute("paint.stroke", click).unwrap();
    assert_eq!(gray8(&s, 50, 50), headless, "a live low-flow click commits as the headless one");
}
