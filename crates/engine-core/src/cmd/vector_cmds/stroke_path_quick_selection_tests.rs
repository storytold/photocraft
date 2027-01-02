//! #29349: `path.stroke` with `"tool": "quickSelection"` selects along the path via `select.quick`,
//! combines multiple subpaths even in `replace`/`new` mode into one `"Stroke Path"` history step,
//! skips a subpath that misses the canvas unless they all do, and refuses a `layer` other than the
//! active one and Indexed Color, Bitmap, and Multichannel documents while leaving `select.quick` in
//! Multichannel unchanged.

use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::{Document, Size};
use serde_json::{Value, json};

use super::*;

fn two_color_doc() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300, "background": "transparent"})).unwrap();
    // Red (255, 0, 0) at 0,0..200,200 and blue (0, 128, 255) at 200,0..400,200.
    let red = json!({"knots": [[0.0, 0.0], [200.0, 0.0], [200.0, 200.0], [0.0, 200.0]]});
    let blue = json!({"knots": [[200.0, 0.0], [400.0, 0.0], [400.0, 200.0], [200.0, 200.0]]});
    s.execute("path.set", json!({"name": "work", "path": {"subpaths": [red]}})).unwrap();
    s.execute("path.fill", json!({"name": "work", "color": "#ff0000", "antiAlias": false})).unwrap();
    s.execute("path.set", json!({"name": "work", "path": {"subpaths": [blue]}})).unwrap();
    s.execute("path.fill", json!({"name": "work", "color": "#0080ff", "antiAlias": false})).unwrap();
    s
}

fn layer_rgba(s: &Session, x: i32, y: i32) -> [f32; 4] {
    let st = s.active().unwrap();
    st.active_layer.and_then(|id| st.doc.layer(id)).unwrap().surface().unwrap().rgba(x, y)
}

fn selected_at(s: &Session, x: i32, y: i32) -> f32 {
    s.active().unwrap().doc.selection.as_ref().map_or(0.0, |sel| sel.rgba(x, y)[0])
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

#[test]
fn schema_lists_quick_selection_and_stroke_selects_without_painting() {
    let spec = specs().into_iter().find(|s| s.id == "path.stroke").unwrap();
    assert!(spec.params.contains("quickSelection"), "schema should list quickSelection: {}", spec.params);

    let mut s = two_color_doc();
    let line = json!({"closed": false, "knots": [[50.0, 100.0], [350.0, 100.0]]});
    s.execute("path.set", json!({"name": "Path 1", "path": {"subpaths": [line]}})).unwrap();

    let red_before = layer_rgba(&s, 100, 100);
    let blue_before = layer_rgba(&s, 300, 100);
    let clear_before = layer_rgba(&s, 100, 250);
    let history_before = steps(&s);
    let journal_before = s.journal.len();

    // Also include path/paint-only params that `select.quick` itself rejects if leaked through.
    s.execute(
        "path.stroke",
        json!({
            "name": "Path 1",
            "saved": true,
            "tool": "quickSelection",
            "size": 20,
            "mode": "replace",
            "sampleAllLayers": false,
            "enhanceEdge": false,
            "color": "#00ff00",
            "hardness": 1.0,
            "opacity": 100
        }),
    )
    .unwrap();

    assert_eq!(layer_rgba(&s, 100, 100), red_before, "layer pixels must not change");
    assert_eq!(layer_rgba(&s, 300, 100), blue_before, "layer pixels must not change");
    assert_eq!(layer_rgba(&s, 100, 250), clear_before, "layer pixels must not change");

    assert!(selected_at(&s, 100, 100) > 0.9, "red block should be selected");
    assert!(selected_at(&s, 300, 100) > 0.9, "blue block should be selected");
    assert_eq!(selected_at(&s, 100, 250), 0.0, "transparent area below must not be selected");
    assert_eq!(selected_at(&s, 300, 250), 0.0, "transparent area below must not be selected");

    assert_eq!(steps(&s), history_before + 1, "single History step");
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Stroke Path"));
    assert_eq!(s.journal.len(), journal_before + 1, "only path.stroke is journaled");
    assert_eq!(s.journal.last().unwrap().0, "path.stroke");
}

#[test]
fn multiple_subpaths_select_all_subpaths_even_in_replace_mode_and_undo_in_one_step() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 200, "background": "transparent"})).unwrap();
    let left = json!({"knots": [[20.0, 20.0], [100.0, 20.0], [100.0, 180.0], [20.0, 180.0]]});
    let right = json!({"knots": [[180.0, 20.0], [260.0, 20.0], [260.0, 180.0], [180.0, 180.0]]});
    s.execute("path.set", json!({"name": "work", "path": {"subpaths": [left]}})).unwrap();
    s.execute("path.fill", json!({"name": "work", "color": "#ff0000", "antiAlias": false})).unwrap();
    s.execute("path.set", json!({"name": "work", "path": {"subpaths": [right]}})).unwrap();
    s.execute("path.fill", json!({"name": "work", "color": "#0080ff", "antiAlias": false})).unwrap();

    // Pre-existing selection outside both shapes must be replaced when mode is replace.
    s.execute("select.rect", json!({"x": 120, "y": 80, "width": 20, "height": 20})).unwrap();
    let prior_bounds = s.active().unwrap().doc.selection.as_ref().unwrap().content_bounds();

    let sub0 = json!({"closed": false, "knots": [[40.0, 100.0], [80.0, 100.0]]});
    let sub1 = json!({"closed": false, "knots": [[200.0, 100.0], [240.0, 100.0]]});
    s.execute("path.set", json!({"name": "Path 1", "path": {"subpaths": [sub0, sub1]}})).unwrap();

    let before = steps(&s);
    s.execute("path.stroke", json!({"name": "Path 1", "tool": "quickSelection", "size": 20, "mode": "replace"})).unwrap();

    assert!(selected_at(&s, 60, 100) > 0.9, "first subpath must stay selected");
    assert!(selected_at(&s, 220, 100) > 0.9, "second subpath must also be selected");
    assert_eq!(selected_at(&s, 130, 90), 0.0, "prior selection must be replaced");
    assert_eq!(steps(&s), before + 1, "multiple subpaths produce one History step");
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Stroke Path"));

    s.execute("edit.undo", json!({})).unwrap();
    let restored_bounds = s.active().unwrap().doc.selection.as_ref().unwrap().content_bounds();
    assert_eq!(restored_bounds, prior_bounds, "one undo restores earlier selection");
}

#[test]
fn a_subpath_missing_the_canvas_keeps_the_other_subpaths_selection() {
    let on = json!({"closed": false, "knots": [[40.0, 100.0], [80.0, 100.0]]});
    let far = json!({"closed": false, "knots": [[400.0, 100.0], [440.0, 100.0]]});
    // Its box overlaps the bottom right corner, its brush passes outside it.
    let past_corner = json!({"closed": false, "knots": [[340.0, 190.0], [290.0, 240.0]]});
    let stroke = |subpaths: Value, mode: &str| {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 300, "height": 200, "background": "white"})).unwrap();
        s.execute("select.rect", json!({"x": 250, "y": 10, "width": 20, "height": 20})).unwrap();
        s.execute("path.set", json!({"name": "Path 1", "path": {"subpaths": subpaths}})).unwrap();
        s.execute("path.stroke", json!({"name": "Path 1", "tool": "quickSelection", "size": 20, "mode": mode, "sampleAllLayers": true})).unwrap();
        s
    };
    for miss in [&far, &past_corner] {
        for subpaths in [json!([on, miss]), json!([miss, on])] {
            for mode in ["replace", "add"] {
                let s = stroke(subpaths.clone(), mode);
                assert!(selected_at(&s, 60, 100) > 0.9, "{mode} {subpaths}: the subpath on the canvas is selected");
            }
        }
    }
    let s = stroke(json!([far, past_corner]), "add");
    assert!(s.active().unwrap().doc.selection.is_none(), "a path wholly off the canvas is a pasteboard click");
}

#[test]
fn simulate_pressure_checks_the_points_the_command_gets() {
    // Size 1: the segment passes more than half a pixel from every pixel centre, but Simulate Pressure
    // resamples it and adds the point (0.1, 0.1), which seeds the corner pixel.
    let corner = json!({"closed": false, "knots": [[-1.0, 1.2], [1.2, -1.0]]});
    let on = json!({"closed": false, "knots": [[40.0, 100.0], [80.0, 100.0]]});
    let far = json!({"closed": false, "knots": [[400.0, 100.0], [440.0, 100.0]]});
    for others in [json!([on]), json!([far])] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 300, "height": 200, "background": "white"})).unwrap();
        let subpaths = json!([corner, others[0]]);
        s.execute("path.set", json!({"name": "Path 1", "path": {"subpaths": subpaths}})).unwrap();
        s.execute(
            "path.stroke",
            json!({"name": "Path 1", "tool": "quickSelection", "size": 1, "mode": "add", "sampleAllLayers": true, "simulatePressure": true}),
        )
        .unwrap();
        assert!(selected_at(&s, 0, 0) > 0.0, "{subpaths}: the corner subpath is selected");
    }
}

#[test]
fn another_layer_than_the_active_one_is_refused() {
    let mut s = two_color_doc();
    let below = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let active = s.active().unwrap().active_layer.unwrap();
    let line = json!({"closed": false, "knots": [[50.0, 100.0], [150.0, 100.0]]});
    s.execute("path.set", json!({"name": "Path 1", "path": {"subpaths": [line]}})).unwrap();
    let before = steps(&s);

    let err = s.execute("path.stroke", json!({"name": "Path 1", "tool": "quickSelection", "layer": below.0})).unwrap_err().to_string();
    assert!(err.contains("samples the active layer"), "{err}");
    assert_eq!(steps(&s), before, "no history step on refusal");
    assert!(s.active().unwrap().doc.selection.is_none());

    s.execute("path.stroke", json!({"name": "Path 1", "tool": "quickSelection", "layer": active.0, "sampleAllLayers": true})).unwrap();
    assert!(s.active().unwrap().doc.selection.is_some(), "naming the active layer is accepted");
}

#[test]
fn indexed_bitmap_and_multichannel_refuse_stroke_while_select_quick_keeps_multichannel() {
    let line = json!({"closed": false, "knots": [[10.0, 10.0], [50.0, 30.0]]});
    for mode in [ColorMode::Indexed, ColorMode::Bitmap, ColorMode::Multichannel] {
        let mut s = crate::session();
        s.add_document(Document::with_background("doc", Size::new(64, 48), mode, SampleType::U8, Color::WHITE), None);
        s.execute("path.set", json!({"name": "Path 1", "path": {"subpaths": [line]}})).unwrap();
        let before = steps(&s);
        let err = s.execute("path.stroke", json!({"name": "Path 1", "tool": "quickSelection"})).unwrap_err().to_string();
        assert!(err.contains("does not work with"), "{mode:?}: {err}");
        assert_eq!(steps(&s), before, "{mode:?}: no history step on refusal");
        assert!(s.active().unwrap().doc.selection.is_none(), "{mode:?}: no selection created on refusal");

        if mode == ColorMode::Multichannel {
            // `select.quick` itself stays as it is in Multichannel.
            s.execute("select.quick", json!({"points": [[32.0, 24.0]], "size": 10})).unwrap();
            assert!(s.active().unwrap().doc.selection.is_some());
        }
    }
}
