//! #17558: in a Bitmap document, the Pencil paints only pure black (0) or pure white (255), chosen
//! by the foreground's grey ink at the 50 % threshold (148,148,148 black; 149,149,149 white;
//! 30,120,200 and 0,0,255 black; 255,255,0 and 176,176,176 white), Auto Erase toggles black / white
//! / black, and History records "Pencil".

use photocraft_engine::Session;
use serde_json::{Value, json};

fn bitmap_doc(fg: &str, bg: &str) -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 40, "height": 30, "mode": "bitmap", "background": "white"})).unwrap();
    s.execute("tools.setColors", json!({"foreground": fg, "background": bg})).unwrap();
    s
}

fn click(s: &mut Session, extra: Value) {
    let mut p = json!({"points": [[20, 15]], "size": 9});
    if let (Some(o), Some(e)) = (p.as_object_mut(), extra.as_object()) {
        o.extend(e.clone());
    }
    s.execute("paint.pencil", p).unwrap();
}

fn gray8(s: &Session, x: i32, y: i32) -> u8 {
    let st = s.active().unwrap();
    let l = st.active_layer.and_then(|id| st.doc.layer(id)).unwrap();
    let v = l.surface().unwrap().rgba(x, y);
    (v[0].clamp(0.0, 1.0) * 255.0).round() as u8
}

fn assert_all_black_or_white(s: &Session, label: &str) {
    for y in 0..30 {
        for x in 0..40 {
            let v = gray8(s, x, y);
            assert!(v == 0 || v == 255, "{label}: pixel ({x},{y}) is grey {v}, expected 0 or 255");
        }
    }
}

#[test]
fn bitmap_pencil_paints_only_black_or_white_at_fifty_percent_ink() {
    // Black cases (ink >= 50 %): painted onto white Background.
    for (fg, name) in [
        ("#000000", "0,0,0"),
        ("#7f7f7f", "127,127,127"),
        ("#808080", "128,128,128"),
        ("#949494", "148,148,148"),
        ("#1e78c8", "30,120,200"),
        ("#0000ff", "0,0,255"),
    ] {
        let mut s = bitmap_doc(fg, "#ffffff");
        let steps_before = s.active().unwrap().history.past_len();
        click(&mut s, json!({}));
        assert_all_black_or_white(&s, name);
        assert_eq!(gray8(&s, 20, 15), 0, "{name} paints black");
        let st = s.active().unwrap();
        assert_eq!(st.history.past_len(), steps_before + 1);
        assert_eq!(st.history.entries().last().map(String::as_str), Some("Pencil"));
    }

    // White cases (ink < 50 %): first paint black so a white stroke makes a visible change.
    for (fg, name) in [("#959595", "149,149,149"), ("#b0b0b0", "176,176,176"), ("#ffff00", "255,255,0"), ("#ffffff", "255,255,255")] {
        let mut s = bitmap_doc("#000000", "#ffffff");
        click(&mut s, json!({}));
        assert_eq!(gray8(&s, 20, 15), 0, "{name}: black base");
        s.execute("tools.setColors", json!({"foreground": fg})).unwrap();
        click(&mut s, json!({}));
        assert_all_black_or_white(&s, name);
        assert_eq!(gray8(&s, 20, 15), 255, "{name} paints white");
    }
}

#[test]
fn bitmap_pencil_auto_erase_toggles_black_white_black() {
    let mut s = bitmap_doc("#000000", "#ffffff");
    let mut seen = Vec::new();
    for _ in 0..3 {
        click(&mut s, json!({"autoErase": true}));
        assert_all_black_or_white(&s, "autoErase");
        seen.push(gray8(&s, 20, 15));
    }
    assert_eq!(seen, vec![0, 255, 0], "Auto Erase toggles black, white, black");
}

#[test]
fn other_colour_modes_keep_painting_as_today() {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 40, "height": 30, "mode": "gray", "depth": 8})).unwrap();
    s.execute("tools.setColors", json!({"foreground": "#949494"})).unwrap();
    click(&mut s, json!({}));
    let mid = gray8(&s, 20, 15);
    assert!(mid > 50 && mid < 200, "Grayscale keeps painting grey: got {mid}");
}

#[test]
fn bitmap_pencil_dissolve_darken_lighten_keep_todays_grey() {
    // Not measured in #17558: these modes keep painting the foreground's grey, not black or white.
    for (mode, bg, fg) in [("dissolve", "white", "#949494"), ("darken", "white", "#959595"), ("lighten", "black", "#949494")] {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 40, "height": 30, "mode": "bitmap", "background": bg})).unwrap();
        s.execute("tools.setColors", json!({"foreground": fg, "background": "#ffffff"})).unwrap();
        click(&mut s, json!({"mode": mode}));
        let v = gray8(&s, 20, 15);
        assert!(v > 0 && v < 255, "{mode}: the stroke keeps its grey, got {v}");
    }
}

#[test]
fn bitmap_pencil_auto_erase_on_the_quick_mask_keeps_the_raw_background() {
    // A mask or channel takes the Pencil's colours as they are, not as black or white: Auto Erase
    // over the foreground there paints the background's own grey (148,148,148).
    let mut s = bitmap_doc("#000000", "#949494");
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    s.execute("tools.setColors", json!({"foreground": "#000000", "background": "#949494"})).unwrap();
    let quick_mask = |s: &Session| {
        let doc = &s.active().unwrap().doc;
        (doc.quick_mask.as_ref().unwrap().surface.rgba(20, 15)[0].clamp(0.0, 1.0) * 255.0).round() as u8
    };
    click(&mut s, json!({"autoErase": true, "target": "quickMask"}));
    assert_eq!(quick_mask(&s), 0, "the first click paints the foreground");
    click(&mut s, json!({"autoErase": true, "target": "quickMask"}));
    let v = quick_mask(&s);
    assert!(v > 0 && v < 255, "Auto Erase on the Quick Mask paints the background's grey, got {v}");
}
