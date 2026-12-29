//! Stroke Path with the Pencil paints the Pencil tool's hard pixels, not the Brush's soft edge (#27179).

use photocraft_paint::BrushSettings;
use serde_json::{Value, json};

use super::Session;

const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];

/// Strokes the issue's work path, (10.5,10.5) to (70.5,43.5), in black (the Eraser too, through the background colour) on
/// white with `params`; `brush` first edits the session's brush. Returns the pixels that are no longer white, with their
/// colours.
fn stroke(params: Value, brush: impl FnOnce(&mut BrushSettings)) -> Vec<(i32, i32, [f32; 4])> {
    stroke_subpaths(json!([{"closed": false, "knots": [[10.5, 10.5], [70.5, 43.5]]}]), params, brush)
}

/// [`stroke`] for a work path of `subpaths`.
fn stroke_subpaths(subpaths: Value, params: Value, brush: impl FnOnce(&mut BrushSettings)) -> Vec<(i32, i32, [f32; 4])> {
    let mut s: Session = crate::session();
    s.execute("file.new", json!({"width": 90, "height": 60})).unwrap();
    s.execute("path.set", json!({"path": {"subpaths": subpaths}})).unwrap();
    s.execute("tools.setColors", json!({"foreground": "#000000", "background": "#000000"})).unwrap();
    brush(&mut s.tools.brush);
    s.execute("path.stroke", params).unwrap();
    let st = s.active().unwrap();
    let surf = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    (0..60).flat_map(|y| (0..90).map(move |x| (x, y))).map(|(x, y)| (x, y, surf.rgba(x, y))).filter(|p| p.2 != WHITE).collect()
}

fn grey(painted: &[(i32, i32, [f32; 4])]) -> usize {
    painted.iter().filter(|p| p.2 != BLACK).count()
}

#[test]
fn the_pencil_paints_the_same_pixels_as_the_pencil_tool_and_none_of_them_grey() {
    // The Pencil tool along the same two points: how many pixels each size, angle and roundness paints, and where the
    // line starts and ends.
    for (size, angle, roundness, count, corners) in [
        (2.0, 0.0, 1.0, 157, [10, 10, 71, 44]),
        (3.0, 0.0, 1.0, 255, [9, 9, 71, 44]),
        (4.0, 0.0, 1.0, 285, [9, 9, 72, 45]),
        (4.0, 30.0, 0.25, 283, [9, 9, 72, 45]),
    ] {
        let painted = stroke(json!({"tool": "pencil", "size": size}), |b| (b.angle, b.roundness) = (angle, roundness));
        let (x, y) = (painted.iter().map(|p| p.0), painted.iter().map(|p| p.1));
        let covered = [x.clone().min(), y.clone().min(), x.max(), y.max()].map(Option::unwrap);
        assert_eq!((painted.len(), grey(&painted), covered), (count, 0, corners), "tip {size}/{angle}/{roundness}: (painted, grey, corners)");
    }
}

#[test]
fn hardness_does_not_change_the_pencils_pixels_at_any_size() {
    // A 17 px Pencil tool tip has a narrower rim below Hardness 100; Stroke Path was measured without that difference.
    for size in [1, 4, 17] {
        let hard = stroke(json!({"tool": "pencil", "size": size, "hardness": 1.0}), |_| ());
        assert_eq!(grey(&hard), 0, "size {size}: hard");
        for hardness in [0.5, 0.0] {
            let painted = stroke(json!({"tool": "pencil", "size": size, "hardness": hardness}), |_| ());
            assert!(painted == hard, "size {size}, hardness {hardness}: {} pixels, {} grey; hard {}", painted.len(), grey(&painted), hard.len());
        }
    }
}

#[test]
fn a_low_flow_brush_still_gives_the_pencil_its_full_colour() {
    let full = stroke(json!({"tool": "pencil", "size": 4}), |_| ());
    let low = stroke(json!({"tool": "pencil", "size": 4}), |b| b.flow = 0.1);
    assert!(low == full, "{} pixels, {} grey; full flow {}", low.len(), grey(&low), full.len());
}

#[test]
fn the_brush_and_the_eraser_keep_their_soft_edge() {
    let brush = stroke(json!({"tool": "brush", "size": 4}), |_| ());
    assert!(grey(&brush) > 0, "the Brush's line has partly covered pixels");
    let eraser = stroke(json!({"tool": "eraser", "size": 4}), |_| ());
    assert!(eraser == brush, "the Eraser erases with the same tip");
}

/// Curves and closed subpaths were measured separately from straight lines (#29158).
#[test]
fn curved_and_closed_paths_get_hard_pencil_pixels_unless_simulating_pressure() {
    let curved = json!([{"closed": false, "knots": [[10.5, 10.5], {"anchor": [70.5, 43.5], "in": [40.5, 10.5]}]}]);
    let closed = json!([{"closed": true, "knots": [[10.5, 10.5], [70.5, 20.5], [30.5, 50.5]]}]);
    for (what, subpaths) in [("curved", curved), ("closed", closed)] {
        let stroke = |tool: &str, size: u32, hardness: f32, simulate: bool| {
            let params = json!({"tool": tool, "size": size, "hardness": hardness, "simulatePressure": simulate});
            stroke_subpaths(subpaths.clone(), params, |_| ())
        };
        for (size, hardness) in [(4, 1.0), (9, 0.5), (9, 0.0)] {
            let pencil = stroke("pencil", size, hardness, false);
            assert!(!pencil.is_empty(), "{what}, {size} px");
            assert_eq!(grey(&pencil), 0, "{what}, {size} px at hardness {hardness}");
        }
        let hard_brush = stroke("brush", 4, 1.0, false);
        assert!(grey(&hard_brush) > 0, "{what}: the hard Brush keeps its partly covered pixels");
        assert!(stroke("eraser", 4, 1.0, false) == hard_brush, "{what}: Eraser");
        let simulated = stroke("pencil", 4, 1.0, true);
        assert!(grey(&simulated) > 0 && simulated == stroke("brush", 4, 1.0, true), "{what}: simulated pressure");
    }
}

/// Not measured, so as before: with simulated pressure the Pencil still strokes like a hard Brush.
#[test]
fn simulated_pressure_keeps_the_pencils_earlier_line() {
    let simulated = |tool: &str| stroke(json!({"tool": tool, "size": 9, "hardness": 1.0, "simulatePressure": true}), |b| b.pressure_size = true);
    let pencil = simulated("pencil");
    assert!(!pencil.is_empty() && pencil == simulated("brush"));
}
