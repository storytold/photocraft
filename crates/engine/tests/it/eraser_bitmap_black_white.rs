//! #17702: in a Bitmap document, the Eraser (Brush, Pencil and Block modes) paints the background
//! colour as pure black (0) or pure white (255) using its Grayscale-document value at 50 % ink
//! (148,148,148 and 255,0,0 -> black; 149,149,149 and 255,255,0 -> white), records "Eraser" in
//! History, and leaves RGB, Grayscale, CMYK and Lab documents unchanged.

use photocraft_engine::Session;
use serde_json::json;

fn bitmap_doc(canvas_bg: &str, swatch_bg: &str) -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 48, "height": 48, "mode": "bitmap", "background": canvas_bg})).unwrap();
    s.execute("tools.setColors", json!({"foreground": "#000000", "background": swatch_bg})).unwrap();
    s
}

fn gray8(s: &Session, x: i32, y: i32) -> u8 {
    let st = s.active().unwrap();
    let l = st.active_layer.and_then(|id| st.doc.layer(id)).unwrap();
    let v = l.surface().unwrap().rgba(x, y);
    (v[0].clamp(0.0, 1.0) * 255.0).round() as u8
}

fn assert_all_black_or_white(s: &Session, label: &str) {
    for y in 0..48 {
        for x in 0..48 {
            let v = gray8(s, x, y);
            assert!(v == 0 || v == 255, "{label}: pixel ({x},{y}) is grey {v}, expected 0 or 255");
        }
    }
}

fn erase(s: &mut Session, mode: &str) {
    match mode {
        "brush" => s.execute("paint.stroke", json!({"points": [[24, 24]], "size": 15, "hardness": 1.0, "erase": true})).unwrap(),
        "pencil" => s.execute("paint.pencil", json!({"points": [[24, 24]], "size": 15, "erase": true})).unwrap(),
        "block" => s.execute("paint.pencil", json!({"points": [[24, 24]], "erase": true, "block": true})).unwrap(),
        other => panic!("unknown eraser mode {other}"),
    };
}

#[test]
fn bitmap_eraser_writes_only_black_or_white_across_all_three_modes() {
    for mode in ["brush", "pencil", "block"] {
        // Black background colours (ink >= 50 %) erasing on a white Background -> 0.
        for (bg, name) in [("#808080", "128,128,128"), ("#949494", "148,148,148"), ("#ff0000", "255,0,0")] {
            let mut s = bitmap_doc("white", bg);
            let steps = s.active().unwrap().history.past_len();
            erase(&mut s, mode);
            assert_all_black_or_white(&s, &format!("{mode}/{name}"));
            assert_eq!(gray8(&s, 24, 24), 0, "{mode}/{name} paints black");
            let st = s.active().unwrap();
            assert_eq!(st.history.past_len(), steps + 1);
            assert_eq!(st.history.entries().last().map(String::as_str), Some("Eraser"));
        }

        // White background colours (ink < 50 %) erasing on a black Background -> 255.
        for (bg, name) in [("#959595", "149,149,149"), ("#ffff00", "255,255,0"), ("#ffffff", "255,255,255")] {
            let mut s = bitmap_doc("black", bg);
            let steps = s.active().unwrap().history.past_len();
            erase(&mut s, mode);
            assert_all_black_or_white(&s, &format!("{mode}/{name}"));
            assert_eq!(gray8(&s, 24, 24), 255, "{mode}/{name} paints white");
            let st = s.active().unwrap();
            assert_eq!(st.history.past_len(), steps + 1);
            assert_eq!(st.history.entries().last().map(String::as_str), Some("Eraser"));
        }
    }
}

#[test]
fn other_colour_modes_keep_erasing_as_today() {
    // Grayscale Background still erases to grey 148 (not thresholded to 0).
    let mut g = Session::new();
    g.execute("file.new", json!({"width": 40, "height": 40, "mode": "gray", "background": "white"})).unwrap();
    g.execute("tools.setColors", json!({"background": "#949494"})).unwrap();
    g.execute("paint.stroke", json!({"points": [[20, 20]], "size": 15, "hardness": 1.0, "erase": true})).unwrap();
    let mid = gray8(&g, 20, 20);
    assert!(mid > 50 && mid < 200, "Grayscale keeps grey background: got {mid}");

    // RGB, CMYK and Lab Background still erase to the background colour.
    for mode in ["rgb", "cmyk", "lab"] {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 32, "height": 32, "mode": mode, "background": "white"})).unwrap();
        s.execute("tools.setColors", json!({"background": "#ff0000"})).unwrap();
        s.execute("paint.stroke", json!({"points": [[16, 16]], "size": 13, "hardness": 1.0, "erase": true})).unwrap();
        let st = s.active().unwrap();
        let px = st.doc.layers[0].surface().unwrap().rgba(16, 16);
        assert!(px[0] > 0.7 && px[1] < 0.4, "{mode} keeps red background: {px:?}");
    }
}

#[test]
fn bitmap_clear_mode_live_preview_writes_only_black_or_white() {
    // `mode: "clear"` erases without the `erase` param; its soft-edged live preview (which the
    // commit takes over) keeps black and white only, as the committed stroke does.
    let s = bitmap_doc("black", "#ffffff");
    let p = json!({"points": [[24, 24]], "size": 21, "hardness": 0.0, "mode": "clear"});
    let live = photocraft_engine::brush_cmds::LiveStroke::begin(&s, &p).unwrap();
    let surf = live.doc.layers[0].surface().unwrap();
    for y in 0..48 {
        for x in 0..48 {
            let v = (surf.rgba(x, y)[0].clamp(0.0, 1.0) * 255.0).round() as u8;
            assert!(v == 0 || v == 255, "preview pixel ({x},{y}) is grey {v}");
        }
    }
    assert_eq!((surf.rgba(24, 24)[0] * 255.0).round() as u8, 255, "the clear stroke erases to white");
}
