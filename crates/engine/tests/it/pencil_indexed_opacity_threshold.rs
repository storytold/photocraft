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
fn a_partly_selected_area_thresholds_opacity_times_selection() {
    // Inside a 75 % selection, coverage * opacity * selection is >= 0.5 at 100 % and 75 % opacity
    // (both paint the full black dab) and < 0.5 at 50 % opacity (paints nothing).
    let in_selection = |percent: i32| {
        let mut s = indexed_doc();
        let doc = std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut());
        doc.selection = Some(photocraft_raster::Surface::with_default(photocraft_doc::PixelFormat::GRAY8, &[0.75]));
        s.execute("tools.setColors", json!({"foreground": "#000000"})).unwrap();
        click_at(&mut s, percent);
        pixels(&s)
    };
    let mut unmasked = indexed_doc();
    unmasked.execute("tools.setColors", json!({"foreground": "#000000"})).unwrap();
    click_at(&mut unmasked, 100);
    let full = pixels(&unmasked);

    assert_eq!(in_selection(100), full, "100 % inside a 75 % selection paints full black");
    assert_eq!(in_selection(75), full, "75 % inside a 75 % selection paints full black");
    assert!(in_selection(50).iter().all(|&p| p == WHITE), "50 % inside a 75 % selection paints nothing");
}

/// #25530: in an Indexed Color document with white, black and red (220,30,30), a black Pencil
/// stroke over a 50 % or feathered selection never blends partially selected pixels into red:
/// pixels with coverage * opacity * selection >= 0.5 take full black, and pixels below stay white.
#[test]
fn indexed_pencil_in_fifty_percent_and_feathered_selection_never_blends_to_red() {
    let at_fifty_percent_selection = |percent: i32| {
        let mut s = indexed_doc();
        let doc = std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut());
        doc.selection = Some(photocraft_raster::Surface::with_default(photocraft_doc::PixelFormat::GRAY8, &[0.5]));
        s.execute("tools.setColors", json!({"foreground": "#000000"})).unwrap();
        click_at(&mut s, percent);
        pixels(&s)
    };

    // 50 % in GRAY8 is 128/255 (~0.502): 100 % opacity passes (>= 0.5) and paints full black;
    // 75 % and 50 % opacity fall below 0.5 and paint nothing. None of them paint red.
    let at_100 = at_fifty_percent_selection(100);
    assert!(at_100.contains(&BLACK), "100 % opacity in a 50 % selection paints full black");
    assert!(!at_100.contains(&RED), "100 % opacity in a 50 % selection must not blend to red");
    for op in [50, 75] {
        let px = at_fifty_percent_selection(op);
        assert!(px.iter().all(|&p| p == WHITE), "opacity {op} % in a 50 % selection paints nothing (never red)");
    }

    // Feathered selection ramp from 0 to 1 across the dab: passing pixels turn solid black,
    // failing pixels stay white, and no pixel blends into red along the feathered edge.
    let mut s = indexed_doc();
    let mut feather = photocraft_raster::Surface::new(photocraft_doc::PixelFormat::GRAY8);
    for y in 0..64 {
        for x in 0..64 {
            let level = (x as f32 / 40.0).clamp(0.0, 1.0);
            feather.write_pixel(x, y, &[level]);
        }
    }
    std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut()).selection = Some(feather);
    s.execute("tools.setColors", json!({"foreground": "#000000"})).unwrap();
    click_at(&mut s, 100);
    let px = pixels(&s);
    assert!(!px.contains(&RED), "feathered selection edge must not paint a red band");
    assert_eq!(rgb8(&s, 18, 20), WHITE, "below-50 % side of the feathered dab stays white");
    assert_eq!(rgb8(&s, 22, 20), BLACK, "above-50 % side of the feathered dab paints full black");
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

/// A selection rising from 0 at the left edge to 255 at x = 40, or one flat `level`.
fn select_levels(s: &mut Session, flat: Option<u8>) {
    let mut sel = photocraft_raster::Surface::new(photocraft_doc::PixelFormat::GRAY8);
    for y in 0..64 {
        for x in 0..64 {
            sel.write_pixel(x, y, &[flat.map_or((x as f32 / 40.0).min(1.0), |l| f32::from(l) / 255.0)]);
        }
    }
    std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut()).selection = Some(sel);
}

/// Every tool that paints an Indexed or a Bitmap Background, as command and parameters.
fn painting_tools() -> Vec<(&'static str, &'static str, serde_json::Value)> {
    let dab = json!([[20, 20]]);
    vec![
        ("Pencil", "paint.pencil", json!({"points": dab, "size": 9})),
        ("Brush", "paint.stroke", json!({"points": dab, "size": 9})),
        ("soft Brush", "paint.stroke", json!({"points": dab, "size": 9, "hardness": 0.0})),
        ("Brush fill", "paint.stroke", json!({"points": [[14, 14], [28, 14], [28, 28], [14, 28]], "size": 9, "fill": true, "hardness": 1.0})),
        ("Eraser", "paint.stroke", json!({"points": dab, "size": 9, "erase": true})),
        ("Eraser, Pencil", "paint.pencil", json!({"points": dab, "size": 9, "erase": true})),
        ("Eraser, Block", "paint.pencil", json!({"points": dab, "erase": true, "block": true})),
    ]
}

/// The document after `cmd` in black at `opacity`, checked against the live stroke's pixels.
fn painted(doc: fn() -> Session, flat: Option<u8>, cmd: &str, params: &serde_json::Value, opacity: f32) -> Vec<[u8; 3]> {
    use photocraft_engine::brush_cmds::{LiveStroke, LiveStrokeExt};
    let run = |live: bool| {
        let mut s = doc();
        s.execute("tools.setColors", json!({"foreground": "#000000", "background": "#000000"})).unwrap();
        select_levels(&mut s, flat);
        let mut p = params.clone();
        p["opacity"] = json!(opacity);
        p["seed"] = json!(7);
        if live {
            let stroke = LiveStroke::begin_with(&s, cmd, &p).unwrap();
            s.offer_live_stroke(stroke).unwrap();
            let r = s.execute(cmd, p).unwrap();
            assert_eq!(r["fromLive"], json!(true), "{cmd} {params}: the live stroke's pixels are taken");
        } else {
            s.execute(cmd, p).unwrap();
        }
        pixels(&s)
    };
    let done = run(false);
    if params["fill"] != json!(true) {
        assert_eq!(run(true), done, "{cmd} {params} at opacity {opacity}: live and finished stroke agree");
    }
    done
}

/// #27097: in a partly selected area each tool paints a pixel fully in its own colour where opacity
/// times selection level is at least 50 %, and leaves it alone elsewhere, in both modes.
#[test]
fn every_tool_switches_on_opacity_times_selection() {
    for (mode, doc) in [("Indexed", indexed_doc as fn() -> Session), ("Bitmap", bitmap_doc)] {
        for (tool, cmd, params) in painting_tools() {
            let block = params["block"] == json!(true);
            let full = painted(doc, Some(255), cmd, &params, 1.0);
            assert!(full.contains(&BLACK), "{mode} {tool} paints");
            for opacity in [1.0_f32, 0.75, 0.5] {
                // Block mode has no Opacity.
                let used = if block { 1.0 } else { opacity };
                let case = format!("{mode} {tool} at opacity {opacity}");
                let half = painted(doc, Some(128), cmd, &params, opacity);
                if used == 1.0 {
                    assert_eq!(half, full, "{case}: a 50 % selection paints the whole dab");
                } else {
                    assert!(half.iter().all(|&p| p == WHITE), "{case}: a 50 % selection paints nothing");
                }
                let ramp = painted(doc, None, cmd, &params, opacity);
                for (i, (&got, &whole)) in ramp.iter().zip(&full).enumerate() {
                    let level = ((i % 64) as f32 / 40.0).min(1.0);
                    let level = (level * 255.0).round() / 255.0;
                    let want = if used * level >= 0.5 { whole } else { WHITE };
                    assert_eq!(got, want, "{case}: pixel ({}, {}) at selection {level}", i % 64, i / 64);
                }
            }
        }
    }
}

/// The Brush tips whose partly covered pixels keep their coverage (#19259) follow the same switch:
/// inside a 50 % selection they paint what they paint without one, or nothing.
#[test]
fn a_squashed_brush_tip_does_not_blend_by_the_selection() {
    let params = json!({"points": [[20, 20]], "size": 12, "brush": {"roundness": 0.4, "hardness": 1.0}});
    let full = painted(indexed_doc, Some(255), "paint.stroke", &params, 1.0);
    assert!(full.contains(&BLACK));
    assert_eq!(painted(indexed_doc, Some(128), "paint.stroke", &params, 1.0), full);
    assert!(painted(indexed_doc, Some(128), "paint.stroke", &params, 0.75).iter().all(|&p| p == WHITE));
}

/// Opacity from 50 % up is only a switch: a Wet Edges stroke keeps its full-opacity shape, which two
/// close grays in the table tell apart.
#[test]
fn wet_edges_paint_the_same_at_seventy_five_as_at_one_hundred_percent() {
    fn grays() -> Session {
        let mut s = indexed_doc();
        let doc = std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut());
        doc.color_table = Some(ColorTable { colors: vec![WHITE, BLACK, [105; 3], [128; 3]], transparent: None });
        s
    }
    let params = json!({"points": [[32, 32]], "size": 30, "smoothing": 0,
        "brush": {"wetEdges": true, "hardness": 1.0, "pressureSize": false}});
    let full = painted(grays, Some(255), "paint.stroke", &params, 1.0);
    assert!(full.iter().any(|&p| p != WHITE));
    assert_eq!(painted(grays, Some(255), "paint.stroke", &params, 0.75), full);
}
