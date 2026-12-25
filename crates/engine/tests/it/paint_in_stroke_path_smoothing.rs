//! #29314: Stroke Path covers the whole path with every tool that paints through its own `paint.*` command. The tool's
//! Smoothing made the stroke trail behind the path and stop before its end.

use photocraft_engine::Session;
use serde_json::{Value, json};

/// The tools of the list that leave visible paint all along the striped layer.
const TOOLS: [&str; 10] = ["dodge", "burn", "sponge", "smudge", "blur", "sharpen", "patternStamp", "cloneStamp", "historyBrush", "mixerBrush"];

/// Stroke Path with this tool; the source, three pixels off the stripes, is the Clone Stamp's.
fn stroke_path(s: &mut Session, tool: &str) -> (Vec<[f32; 4]>, Vec<[f32; 4]>) {
    run(s, "path.stroke", json!({"tool": tool, "source": [53, 50]}))
}

/// A 400 × 100 document with a striped layer over its white Open state, a 20 px hard brush with this Smoothing, and a
/// work path with these knots.
fn session(smoothing: f64, closed: bool, knots: &Value) -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 400, "height": 100, "background": "white"})).unwrap();
    let rect = |x: i32, w: i32| json!({"knots": [[x, 0], [x + w, 0], [x + w, 100], [x, 100]]});
    let stripes: Vec<Value> = (0..50).map(|i| rect(i * 8, 4)).collect();
    for (subpaths, color) in [(vec![rect(0, 400)], "#a06040"), (stripes, "#4070a0")] {
        s.execute("path.set", json!({"path": {"subpaths": subpaths}})).unwrap();
        s.execute("path.fill", json!({"color": color})).unwrap();
    }
    s.execute("tools.setBrush", json!({"brush": {"size": 20, "hardness": 1.0, "smoothing": {"enabled": true, "amount": smoothing}}})).unwrap();
    s.execute("path.set", json!({"path": {"subpaths": [{"closed": closed, "knots": knots}]}})).unwrap();
    s
}

fn pixels(s: &Session) -> Vec<[f32; 4]> {
    let st = s.active().unwrap();
    let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    (0..100).flat_map(|y| (0..400).map(move |x| (x, y))).map(|(x, y)| surface.rgba(x, y)).collect()
}

/// The pixels before and after `cmd` with these params.
fn run(s: &mut Session, cmd: &str, params: Value) -> (Vec<[f32; 4]>, Vec<[f32; 4]>) {
    let before = pixels(s);
    s.execute(cmd, params.clone()).unwrap_or_else(|e| panic!("{cmd} {params}: {e}"));
    (before, pixels(s))
}

/// Whether the stroke changed anything in these columns and rows.
fn painted((before, after): &(Vec<[f32; 4]>, Vec<[f32; 4]>), x: std::ops::Range<usize>, y: std::ops::Range<usize>) -> bool {
    y.flat_map(|y| x.clone().map(move |x| y * 400 + x)).any(|i| before[i] != after[i])
}

#[test]
fn every_tool_paints_an_open_path_to_its_end_whatever_its_smoothing() {
    let knots = json!([[50, 50], [350, 50]]);
    for tool in TOOLS {
        let [plain, smoothed] = [0.0, 0.5].map(|smoothing| stroke_path(&mut session(smoothing, false, &knots), tool));
        assert!(painted(&smoothed, 45..55, 40..60), "{tool} paints the start");
        assert!(painted(&smoothed, 345..360, 40..60), "{tool} paints the end");
        assert!(plain.1 == smoothed.1, "{tool}: Smoothing changes the stroke");
    }
}

#[test]
fn every_tool_paints_a_closed_path_all_the_way_round() {
    // The closing side is the left one, from (50, 80) back up to (50, 20).
    let knots = json!([[50, 20], [350, 20], [350, 80], [50, 80]]);
    for tool in TOOLS {
        let stroke = stroke_path(&mut session(0.5, true, &knots), tool);
        assert!(painted(&stroke, 40..60, 35..45), "{tool} paints the closing side");
    }
}

#[test]
fn stroke_path_leaves_the_smoothing_setting_and_hand_painted_strokes_alone() {
    let mut s = session(0.5, false, &json!([[50, 20], [350, 20]]));
    let smoothing = s.tools.brush.smoothing.clone();
    s.execute("path.stroke", json!({"tool": "dodge"})).unwrap();
    assert_eq!(s.tools.brush.smoothing, smoothing);
    let by_hand = run(&mut s, "paint.dodge", json!({"points": [[50, 70], [350, 70]]}));
    assert!(painted(&by_hand, 45..55, 60..80), "the stroke starts at its first point");
    assert!(!painted(&by_hand, 345..360, 60..80), "Smoothing still trails behind a stroke painted by hand");
}
