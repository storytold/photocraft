//! #26054: Image › Adjustments › Replace Color is unavailable on RGB 32-bit documents, hidden
//! pixel layers and multi-layer selections, stops with the empty-layer alert on an empty pixel
//! layer, and keeps working everywhere else it worked (including unmeasured cases).

use photocraft_color::ColorMode;
use serde_json::{Value, json};

use crate::Session;
use crate::adjust_cmds::{REPLACE_COLOR_EMPTY, REPLACE_COLOR_ID, REPLACE_COLOR_UNAVAILABLE};

/// A 32 x 24 document with a white Background and a red pixel layer above it, active.
fn doc_at(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24, "depth": depth, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    paint(&mut s, [1.0, 0.0, 0.0, 1.0]);
    s
}

/// Fills the whole active layer with `rgba` directly (with alpha 0, mimics an erased layer).
fn paint(s: &mut Session, rgba: [f32; 4]) {
    s.edit("paint", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let px = photocraft_raster::from_rgba(&surf.format(), rgba);
        surf.fill_rect(photocraft_geom::Rect::new(0, 0, 32, 24), &px);
        Ok(())
    })
    .unwrap();
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

fn params() -> Value {
    json!({"color": "#ff0000", "fuzziness": 80, "hue": 120})
}

fn pixel(s: &Session, x: i32, y: i32) -> [f32; 4] {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y)
}

fn assert_refused(s: &mut Session, case: &str) {
    assert!(!s.is_enabled(REPLACE_COLOR_ID), "{case}: Replace Color is greyed");
    let before = steps(s);
    let err = s.execute(REPLACE_COLOR_ID, params()).unwrap_err().to_string();
    assert!(err.contains(REPLACE_COLOR_UNAVAILABLE), "{case}: {err}");
    assert_eq!(steps(s), before, "{case}: no history state");
}

fn assert_works(s: &mut Session, case: &str) {
    assert!(s.is_enabled(REPLACE_COLOR_ID), "{case}: Replace Color is available");
    let before = steps(s);
    s.execute(REPLACE_COLOR_ID, params()).unwrap_or_else(|e| panic!("{case}: {e}"));
    assert_eq!(steps(s), before + 1, "{case}: one history state");
}

#[test]
fn rgb_32_bit_document_refuses_replace_color() {
    let mut s = doc_at(32);
    assert_refused(&mut s, "RGB 32-bit");
}

#[test]
fn hidden_pixel_layer_refuses_replace_color() {
    let mut s = doc_at(8);
    let hidden_id = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.setProps", json!({"visible": false})).unwrap();
    assert_refused(&mut s, "hidden active pixel layer");

    // An explicit alpha-channel target while the active pixel layer is hidden stays available.
    s.execute("channel.new", json!({"name": "Alpha", "fill": "white"})).unwrap();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    assert!(s.disabled_reason_with(REPLACE_COLOR_ID, &json!({"target": {"channel": 0}})).is_none(), "explicit alpha target while active layer is hidden");

    // Naming the hidden layer while a visible pixel layer is active is also refused.
    s.execute("layer.new.layer", json!({})).unwrap();
    let visible_id = s.active().unwrap().active_layer.unwrap();
    paint(&mut s, [1.0, 0.0, 0.0, 1.0]);
    let reason = s.disabled_reason_with(REPLACE_COLOR_ID, &json!({"layer": hidden_id.0})).expect("named hidden layer is disabled");
    assert!(reason.contains(REPLACE_COLOR_UNAVAILABLE), "named hidden layer reason: {reason}");
    let mut named_hidden = params();
    named_hidden["layer"] = json!(hidden_id.0);
    let before = steps(&s);
    let err = s.execute(REPLACE_COLOR_ID, named_hidden).unwrap_err().to_string();
    assert!(err.contains(REPLACE_COLOR_UNAVAILABLE), "named hidden layer execute: {err}");
    assert_eq!(steps(&s), before, "named hidden layer: no history state");

    // Naming a visible pixel layer while a group is active stays enabled and succeeds.
    s.execute("layer.new.group", json!({})).unwrap();
    assert!(!s.is_enabled(REPLACE_COLOR_ID), "active group alone is disabled");
    assert!(s.disabled_reason_with(REPLACE_COLOR_ID, &json!({"layer": visible_id.0})).is_none(), "named visible pixel layer while group is active");
    let mut named_visible = params();
    named_visible["layer"] = json!(visible_id.0);
    let before = steps(&s);
    s.execute(REPLACE_COLOR_ID, named_visible).expect("named visible pixel layer executes");
    assert_eq!(steps(&s), before + 1, "named visible pixel layer adds one history state");
}

#[test]
fn multiple_selected_layers_refuse_replace_color() {
    let mut s = doc_at(8);
    s.execute("layer.new.layer", json!({})).unwrap();
    paint(&mut s, [0.0, 0.0, 1.0, 1.0]);
    s.execute("select.allLayers", json!({})).unwrap();
    assert!(s.active().unwrap().selected_layers().len() >= 2, "several layers selected");
    assert_refused(&mut s, "several layers selected");
}

#[test]
fn empty_and_erased_pixel_layers_stop_with_empty_layer_alert() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    assert!(s.is_enabled(REPLACE_COLOR_ID), "menu item stays enabled on an empty pixel layer");
    let before = steps(&s);
    let err = s.execute(REPLACE_COLOR_ID, params()).unwrap_err().to_string();
    assert!(err.contains(REPLACE_COLOR_EMPTY), "empty layer: {err}");
    assert_eq!(steps(&s), before, "empty layer adds no history state");

    // Erased pixels keep nonzero RGB bytes with alpha 0 and must still count as empty.
    paint(&mut s, [1.0, 0.0, 0.0, 0.0]);
    let before = steps(&s);
    let err = s.execute(REPLACE_COLOR_ID, params()).unwrap_err().to_string();
    assert!(err.contains(REPLACE_COLOR_EMPTY), "erased layer: {err}");
    assert_eq!(steps(&s), before, "erased layer adds no history state");

    // Painting visible pixels again lets Replace Color run.
    paint(&mut s, [1.0, 0.0, 0.0, 1.0]);
    assert_works(&mut s, "painted again");
}

#[test]
fn supported_modes_depths_locks_and_selections_keep_working() {
    for depth in [8, 16] {
        assert_works(&mut doc_at(depth), &format!("RGB {depth}-bit"));
    }
    for (mode_cmd, want_mode) in [("cmyk", ColorMode::Cmyk), ("lab", ColorMode::Lab), ("grayscale", ColorMode::Grayscale), ("indexedColor", ColorMode::Indexed)]
    {
        let mut s = doc_at(8);
        s.execute(&format!("image.mode.{mode_cmd}"), json!({})).unwrap();
        assert_works(&mut s, mode_cmd);
        assert_eq!(s.active().unwrap().doc.mode, want_mode, "{mode_cmd}: mode kept");
    }

    // Transparency-locked layer keeps working.
    let mut s = doc_at(8);
    s.execute("layer.setProps", json!({"locks": {"transparency": true}})).unwrap();
    assert_works(&mut s, "Lock transparent pixels");

    // Semi-transparent pixels: colour changes, alpha stays.
    let mut s = doc_at(8);
    paint(&mut s, [1.0, 0.0, 0.0, 0.5]);
    let before = pixel(&s, 8, 8);
    assert_works(&mut s, "semi-transparent pixels");
    let after = pixel(&s, 8, 8);
    assert!(after[1] > before[1] + 0.5, "semi-transparent colour shifted: {before:?} -> {after:?}");
    assert!((after[3] - before[3]).abs() < 1e-2, "semi-transparent alpha kept: {before:?} -> {after:?}");

    // Active selection: only pixels inside change.
    let mut s = doc_at(8);
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 16, "height": 24})).unwrap();
    let (in0, out0) = (pixel(&s, 4, 8), pixel(&s, 24, 8));
    assert_works(&mut s, "active selection");
    assert!(pixel(&s, 4, 8)[1] > in0[1] + 0.5, "inside selection changed");
    assert_eq!(pixel(&s, 24, 8), out0, "outside selection untouched");
}

#[test]
fn unmeasured_cases_keep_todays_behaviour() {
    // 32-bit Grayscale and Lab were not measured and keep working.
    for mode_cmd in ["grayscale", "lab"] {
        let mut s = doc_at(32);
        s.execute(&format!("image.mode.{mode_cmd}"), json!({})).unwrap();
        assert_works(&mut s, &format!("{mode_cmd} 32-bit"));
    }

    // Visible pixel layer inside a hidden group keeps working.
    let mut s = doc_at(8);
    let layer_id = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.new.groupFromLayers", json!({})).unwrap();
    s.execute("layer.setProps", json!({"visible": false})).unwrap();
    s.execute("layer.select", json!({"layer": layer_id.0})).unwrap();
    assert_works(&mut s, "visible pixel layer inside hidden group");

    // Hidden smart object keeps working.
    let mut s = doc_at(8);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute("layer.setProps", json!({"visible": false})).unwrap();
    assert_works(&mut s, "hidden smart object");
}
