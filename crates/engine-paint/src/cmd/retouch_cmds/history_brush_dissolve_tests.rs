//! #17839, #33992: History Brush in Dissolve mode scatters whole source pixels instead of blending
//! smoothly, with probability following tip coverage × opacity.

use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::{ColorTable, Document, Size};
use serde_json::json;

use crate::Session;

const CENTRE: i32 = 40;
const RADIUS: i32 = 18;

fn rgba8(s: &Session, x: i32, y: i32) -> [u8; 4] {
    let d = s.active().unwrap();
    let p = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y);
    p.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// An 80 × 80 Indexed Color document whose initial snapshot (0) is grey `(128,128,128)` and whose
/// current state is red `(255,0,0)` (both colours present in the document's colour table).
fn indexed_session() -> Session {
    let mut s = crate::session();
    let grey = 128.0 / 255.0;
    let mut doc = Document::with_background("t", Size::new(80, 80), ColorMode::Indexed, SampleType::U8, Color::rgb(grey, grey, grey));
    doc.color_table = Some(ColorTable { colors: vec![[128, 128, 128], [255, 0, 0]], transparent: None });
    s.add_document(doc, None);
    s.execute("select.all", json!({})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s
}

/// An 80 × 80 document whose initial snapshot (0) is grey `(128,128,128)` and whose current state
/// is red (its grey in Grayscale).
fn filled_session(mode: ColorMode, depth: SampleType) -> Session {
    let mut s = crate::session();
    let grey = 128.0 / 255.0;
    s.add_document(Document::with_background("t", Size::new(80, 80), mode, depth, Color::rgb(grey, grey, grey)), None);
    s.execute("select.all", json!({})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s
}

/// An 80 × 80 Bitmap document whose initial snapshot (0) is black and whose current state is white.
fn bitmap_session() -> Session {
    let mut s = crate::session();
    let doc = Document::with_background("t", Size::new(80, 80), ColorMode::Bitmap, SampleType::U8, Color::BLACK);
    s.add_document(doc, None);
    s.execute("select.all", json!({})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#ffffff"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s
}

/// Counts pixels inside `RADIUS` of `(CENTRE, CENTRE)` that equal `source`, and asserts every pixel
/// inside the dab's reach is either `before` or `source` (never a blend).
fn count_scattered(s: &Session, before: [u8; 4], source: [u8; 4], label: &str) -> (usize, usize) {
    let mut changed = 0usize;
    let mut total = 0usize;
    for y in 0..80 {
        for x in 0..80 {
            let px = rgba8(s, x, y);
            assert!(px == before || px == source, "{label}: ({x},{y}) blended to {px:?}, expected {before:?} or {source:?}");
            let (dx, dy) = (x - CENTRE, y - CENTRE);
            if dx * dx + dy * dy <= RADIUS * RADIUS {
                total += 1;
                if px == source {
                    changed += 1;
                }
            }
        }
    }
    (changed, total)
}

#[test]
fn indexed_dissolve_scatters_whole_palette_pixels_following_coverage_times_opacity() {
    let before = [255, 0, 0, 255];
    let source = [128, 128, 128, 255];
    let mut rates = Vec::new();
    for (opacity, range) in [(100, 0.36..=0.58), (50, 0.14..=0.32), (20, 0.04..=0.18)] {
        let mut s = indexed_session();
        s.execute(
            "paint.historyBrush",
            json!({"points": [[CENTRE, CENTRE]], "size": 40, "hardness": 0, "opacity": opacity, "mode": "Dissolve", "snapshot": 0}),
        )
        .unwrap();
        let (changed, total) = count_scattered(&s, before, source, &format!("Indexed opacity {opacity}"));
        let share = changed as f64 / total as f64;
        assert!(range.contains(&share), "Indexed opacity {opacity}: {changed}/{total} ({share:.3}), expected {range:?}");
        rates.push(share);
    }
    assert!(rates[0] > rates[1] && rates[1] > rates[2], "changed share drops with opacity: {rates:?}");
}

#[test]
fn bitmap_dissolve_scatters_only_black_and_white_following_coverage_times_opacity() {
    let before = [255, 255, 255, 255];
    let source = [0, 0, 0, 255];
    let mut rates = Vec::new();
    for (opacity, range) in [(100, 0.36..=0.58), (50, 0.14..=0.32), (20, 0.04..=0.18)] {
        let mut s = bitmap_session();
        s.execute(
            "paint.historyBrush",
            json!({"points": [[CENTRE, CENTRE]], "size": 40, "hardness": 0, "opacity": opacity, "mode": "Dissolve", "snapshot": 0}),
        )
        .unwrap();
        let (changed, total) = count_scattered(&s, before, source, &format!("Bitmap opacity {opacity}"));
        let share = changed as f64 / total as f64;
        assert!(range.contains(&share), "Bitmap opacity {opacity}: {changed}/{total} ({share:.3}), expected {range:?}");
        rates.push(share);
    }
    assert!(rates[0] > rates[1] && rates[1] > rates[2], "changed share drops with opacity: {rates:?}");
}

#[test]
fn bitmap_normal_mode_is_threshold() {
    // Normal mode in Bitmap is Threshold (#17837): a 50 % stroke copies the source pixel whole
    // rather than blending it.
    let mut s = bitmap_session();
    s.execute("paint.historyBrush", json!({"points": [[CENTRE, CENTRE]], "size": 40, "hardness": 0, "opacity": 50, "mode": "Normal", "snapshot": 0})).unwrap();
    let mid = rgba8(&s, CENTRE, CENTRE)[0];
    assert_eq!(mid, 0, "Bitmap Normal mode copies the source whole (Threshold): got {mid}");
}

/// #33992: outside Indexed Color and Bitmap a Dissolve dab blended evenly, as Normal does.
#[test]
fn rgb_and_grayscale_dissolve_scatters_whole_source_pixels() {
    for (name, mode, depth) in [
        ("RGB/8", ColorMode::Rgb, SampleType::U8),
        ("RGB/16", ColorMode::Rgb, SampleType::U16),
        ("Grayscale/8", ColorMode::Grayscale, SampleType::U8),
        ("Grayscale/16", ColorMode::Grayscale, SampleType::U16),
    ] {
        let mut s = filled_session(mode, depth);
        let before = rgba8(&s, CENTRE, CENTRE);
        s.execute("paint.historyBrush", json!({"points": [[CENTRE, CENTRE]], "size": 40, "hardness": 100, "opacity": 50, "mode": "Dissolve", "snapshot": 0}))
            .unwrap();
        let (changed, total) = count_scattered(&s, before, [128, 128, 128, 255], name);
        let share = changed as f64 / total as f64;
        assert!((0.42..=0.58).contains(&share), "{name}: {changed}/{total} ({share:.3}) at 50 % with a hard tip");
    }
}

/// #33992: outside Indexed Color and Bitmap, Erase to History still blends with a Dissolve brush.
#[test]
fn rgb_erase_to_history_blends_in_dissolve() {
    let mut s = filled_session(ColorMode::Rgb, SampleType::U8);
    let p = json!({"points": [[CENTRE, CENTRE]], "size": 40, "hardness": 100, "opacity": 50, "mode": "Dissolve", "snapshot": 0, "eraseToHistory": true});
    s.execute("paint.historyBrush", p).unwrap();
    let red = rgba8(&s, CENTRE, CENTRE)[0];
    assert!(red > 128 && red < 255, "between the source and the red: {red}");
}

/// The live stroke (what the canvas draws, and offers on release) scatters exactly as the command
/// does without live pixels.
#[test]
fn live_stroke_matches_the_direct_command() {
    use super::super::{LiveRetouch, LiveRetouchExt};
    let p = json!({"points": [[CENTRE - 6, CENTRE], [CENTRE + 6, CENTRE]], "size": 40, "hardness": 0, "opacity": 50, "mode": "Dissolve", "snapshot": 0});
    let rgb = || filled_session(ColorMode::Rgb, SampleType::U8);
    let gray16 = || filled_session(ColorMode::Grayscale, SampleType::U16);
    for (name, make) in [("Indexed", indexed_session as fn() -> Session), ("Bitmap", bitmap_session), ("RGB", rgb), ("Grayscale/16", gray16)] {
        let mut direct = make();
        direct.execute("paint.historyBrush", p.clone()).unwrap();

        let mut offered = make();
        let id = offered.active().unwrap().active_layer.unwrap();
        let live = LiveRetouch::begin(&offered, "paint.historyBrush", &p).unwrap();
        let live_px: Vec<_> = (0..80).flat_map(|y| (0..80).map(move |x| (x, y))).map(|(x, y)| live_rgba8(&live, id, x, y)).collect();
        offered.offer_live_retouch(live).unwrap();
        let r = offered.execute("paint.historyBrush", p.clone()).unwrap();
        assert_eq!(r["fromLive"], json!(true), "{name}: the live pixels were taken over");

        let expect: Vec<_> = (0..80).flat_map(|y| (0..80).map(move |x| (x, y))).map(|(x, y)| rgba8(&direct, x, y)).collect();
        assert!(live_px == expect, "{name}: the live stroke differs from the direct command");
        let got: Vec<_> = (0..80).flat_map(|y| (0..80).map(move |x| (x, y))).map(|(x, y)| rgba8(&offered, x, y)).collect();
        assert!(got == expect, "{name}: the committed live stroke differs from the direct command");
        let scattered = expect.iter().filter(|px| **px != expect[0]).count();
        assert!(scattered > 0, "{name}: the stroke changed pixels");
    }
}

fn live_rgba8(live: &super::super::LiveRetouch, id: photocraft_doc::LayerId, x: i32, y: i32) -> [u8; 4] {
    let p = live.doc.layer(id).unwrap().surface().unwrap().rgba(x, y);
    p.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
}
