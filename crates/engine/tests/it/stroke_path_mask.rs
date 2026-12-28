//! #29317: with a layer mask active, Stroke Path's Brush, Pencil and Eraser paint the mask, exactly as the
//! same tool drawn by hand does, and leave the layer's pixels alone.

use photocraft_doc::LayerId;
use photocraft_engine::Session;
use photocraft_raster::Surface;
use serde_json::{Value, json};

const TOOLS: [&str; 3] = ["brush", "pencil", "eraser"];

/// A 100 x 60 document with the open path (15, 30) to (85, 30).
fn document(depth: u32) -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 100, "height": 60, "background": "white", "depth": depth})).unwrap();
    s.execute("path.set", json!({"path": {"subpaths": [{"closed": false, "knots": [[15, 30], [85, 30]]}]}})).unwrap();
    s
}

/// Targets the active layer's mask, with a colour in each swatch.
fn activate_mask(s: &mut Session) {
    s.execute("channel.target.layerMask", json!({})).unwrap();
    s.execute("tools.setColors", json!({"foreground": "#1ea01e", "background": "#c83c00"})).unwrap();
}

/// [`document`] with a red layer above the Background, its new mask active.
fn masked_layer(depth: u32) -> Session {
    let mut s = document(depth);
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    activate_mask(&mut s);
    s
}

/// [`document`] with an Invert adjustment layer, its mask active.
fn invert_layer(depth: u32) -> Session {
    let mut s = document(depth);
    s.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    activate_mask(&mut s);
    s
}

fn active(s: &Session) -> LayerId {
    s.active().unwrap().active_layer.unwrap()
}

fn mask(s: &Session) -> Surface {
    s.active().unwrap().doc.layer(active(s)).unwrap().mask.as_ref().unwrap().surface.clone()
}

fn pixels(s: &Session) -> Option<Surface> {
    s.active().unwrap().doc.layer(active(s)).unwrap().surface().cloned()
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

fn stroke_path(s: &mut Session, tool: &str) {
    s.execute("path.stroke", json!({"tool": tool, "size": 12, "opacity": 50})).unwrap_or_else(|e| panic!("{tool}: {e}"));
}

/// The stroke [`stroke_path`] makes, drawn by hand along the same line.
fn stroke_by_hand(s: &mut Session, tool: &str) {
    let cmd = if tool == "pencil" { "paint.pencil" } else { "paint.stroke" };
    // Written as Stroke Path writes them: a stroke's rounding noise comes from its points.
    let points = json!([[15.0, 30.0, 1.0], [85.0, 30.0, 1.0]]);
    s.execute(cmd, json!({"points": points, "size": 12, "opacity": 0.5, "smoothing": false, "erase": tool == "eraser", "target": "mask"})).unwrap();
}

/// A kind of layer: its name, how to make it at a bit depth, and the depths it is tested at.
type LayerCase = (&'static str, fn(u32) -> Session, &'static [u32]);

#[test]
fn the_mask_takes_the_stroke_the_tool_draws_by_hand() {
    // Invert is not available at 32 bits.
    let layers: [LayerCase; 2] = [("pixel", masked_layer, &[8, 16, 32]), ("adjustment", invert_layer, &[8, 16])];
    for (layer, setup, depths) in layers {
        for tool in TOOLS {
            for &depth in depths {
                let (mut path, mut hand) = (setup(depth), setup(depth));
                let (mask_before, pixels_before) = (mask(&path), pixels(&path));
                stroke_path(&mut path, tool);
                stroke_by_hand(&mut hand, tool);
                let case = format!("{tool} on a {layer} layer, {depth} bits");
                assert_ne!(mask(&path), mask_before, "{case}: the mask changed");
                assert_eq!(mask(&path), mask(&hand), "{case}: same mask as by hand");
                assert_eq!(pixels(&path), pixels_before, "{case}: the pixels stay");
            }
        }
    }
}

#[test]
fn a_grayscale_document_takes_the_same_grey_as_by_hand() {
    for tool in TOOLS {
        let (mut path, mut hand) = (masked_layer(8), masked_layer(8));
        for s in [&mut path, &mut hand] {
            s.execute("image.mode.grayscale", json!({"flatten": false})).unwrap();
            activate_mask(s);
        }
        stroke_path(&mut path, tool);
        stroke_by_hand(&mut hand, tool);
        assert_eq!(mask(&path), mask(&hand), "{tool}");
    }
}

/// `fill` belongs to a hand-drawn stroke: a path is only stroked.
#[test]
fn a_fill_flag_leaves_the_inside_of_the_path_alone() {
    let triangle = json!({"subpaths": [{"closed": true, "knots": [[20, 10], [80, 10], [50, 50]]}]});
    let [plain, flagged] = [json!({}), json!({"fill": true})].map(|extra| {
        let mut s = masked_layer(8);
        s.execute("path.set", json!({"path": triangle})).unwrap();
        let mut params = json!({"tool": "brush", "size": 4});
        params.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let before = mask(&s);
        s.execute("path.stroke", params).unwrap();
        assert_ne!(mask(&s), before, "the path was stroked");
        mask(&s)
    });
    assert_eq!(flagged, plain);
}

#[test]
fn a_selection_limits_the_stroke_and_one_undo_takes_it_back() {
    let mut s = masked_layer(8);
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 50, "height": 60})).unwrap();
    // Two subpaths: still one history step.
    let halves = json!([{"closed": false, "knots": [[15, 20], [85, 20]]}, {"closed": false, "knots": [[15, 40], [85, 40]]}]);
    s.execute("path.set", json!({"path": {"subpaths": halves}})).unwrap();
    for tool in TOOLS {
        let (before, depth) = (mask(&s), steps(&s));
        stroke_path(&mut s, tool);
        let after = mask(&s);
        for y in [20, 40] {
            assert_ne!(after.rgba(30, y), before.rgba(30, y), "{tool}: inside the selection, row {y}");
            assert_eq!(after.rgba(70, y), before.rgba(70, y), "{tool}: outside the selection, row {y}");
        }
        assert_eq!(steps(&s), depth + 1, "{tool}: one step");
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(mask(&s), before, "{tool}: undone");
    }
}

/// Smoothing and Paint Symmetry are for drawing by hand: the stroke keeps to the path, and both stay on.
#[test]
fn smoothing_and_symmetry_leave_the_stroke_on_the_path() {
    let corner = json!({"path": {"subpaths": [{"closed": false, "knots": [[15, 15], [40, 15], [40, 50]]}]}});
    for tool in TOOLS {
        let (mut plain, mut aided) = (masked_layer(8), masked_layer(8));
        aided.execute("tools.setBrush", json!({"brush": {"smoothing": {"enabled": true, "amount": 1.0}}})).unwrap();
        aided.execute("paint.setSymmetry", json!({"mode": "vertical"})).unwrap();
        let axis = aided.active().unwrap().symmetry.clone();
        assert!(axis.is_some());
        for s in [&mut plain, &mut aided] {
            s.execute("path.set", corner.clone()).unwrap();
            stroke_path(s, tool);
        }
        assert_eq!(mask(&aided), mask(&plain), "{tool}");
        assert_eq!(aided.active().unwrap().symmetry, axis, "{tool}: symmetry stays on");
        aided.execute("edit.undo", json!({})).unwrap();
        aided.execute("edit.redo", json!({})).unwrap();
        assert_eq!(aided.active().unwrap().symmetry, axis, "{tool}: also after undo and redo");
    }
}

#[test]
fn the_layer_itself_is_stroked_while_it_is_active() {
    for tool in TOOLS {
        let mut s = masked_layer(8);
        s.execute("channel.target.composite", json!({})).unwrap();
        let (mask_before, pixels_before) = (mask(&s), pixels(&s));
        stroke_path(&mut s, tool);
        assert_eq!(mask(&s), mask_before, "{tool}: the mask stays");
        assert_ne!(pixels(&s), pixels_before, "{tool}: the pixels changed");
    }
}

/// The mask of a hidden layer refuses a stroke by hand, so it refuses the path too, and nothing changes.
#[test]
fn the_mask_of_a_hidden_layer_is_refused_as_by_hand() {
    for setup in [masked_layer, invert_layer] {
        let mut s = setup(8);
        s.execute("paint.setSymmetry", json!({"mode": "vertical"})).unwrap();
        let layer = active(&s);
        s.execute("layer.setProps", json!({"layer": layer.0, "visible": false})).unwrap();
        let (doc, symmetry, before) = (s.active().unwrap().doc.clone(), s.active().unwrap().symmetry.clone(), steps(&s));
        for tool in TOOLS {
            let by_hand = if tool == "pencil" { "paint.pencil" } else { "paint.stroke" };
            let expected = s.execute(by_hand, json!({"points": [[15, 30]], "erase": tool == "eraser", "target": "mask"})).unwrap_err().to_string();
            let error = s.execute("path.stroke", json!({"tool": tool})).unwrap_err().to_string();
            assert!(expected.ends_with("because the target layer is hidden."), "{expected}");
            assert_eq!(error, expected, "{tool}");
        }
        assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &doc), "the document stays");
        assert_eq!((steps(&s), &s.active().unwrap().symmetry), (before, &symmetry));
    }
}

/// Not measured, so as before: the mask of a layer with neither pixels nor an adjustment is refused.
#[test]
fn the_mask_of_a_fill_layer_is_still_refused() {
    let mut s = document(8);
    s.execute("layer.newFillLayer.solidColor", json!({"color": "#0000ff"})).unwrap();
    let before = mask(&s);
    let stroke: Value = json!({"tool": "brush", "target": "mask"});
    assert_eq!(s.execute("path.stroke", stroke).unwrap_err().to_string(), "Stroke Path needs a pixel layer");
    assert_eq!(mask(&s), before);
}
