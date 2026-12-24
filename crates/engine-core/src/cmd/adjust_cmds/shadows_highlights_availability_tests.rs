//! #26564: Image › Adjustments › Shadows/Highlights is unavailable where the reference application
//! refuses it (32-bit RGB, Indexed Color and Multichannel documents, a hidden pixel layer and
//! several selected layers), stops with the empty-layer alert on an empty layer, and keeps working
//! everywhere else it worked. The other adjustments keep today's behaviour.

use serde_json::{Value, json};

use crate::Session;
use crate::adjust_cmds::{SHADOWS_HIGHLIGHTS_EMPTY, SHADOWS_HIGHLIGHTS_UNAVAILABLE};

const SH: &str = "image.adjustments.shadowsHighlights";

/// A 40 x 30 document with a white Background and a red pixel layer above it, active.
fn doc() -> Session {
    doc_at(8)
}

fn doc_at(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "depth": depth, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    paint(&mut s, [1.0, 0.0, 0.0, 1.0]);
    s
}

/// Fills the whole active layer with `rgba` directly, as Edit › Fill (in photocraft-engine-paint) would.
fn paint(s: &mut Session, rgba: [f32; 4]) {
    s.edit("paint", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let px = photocraft_raster::from_rgba(&surf.format(), rgba);
        surf.fill_rect(photocraft_geom::Rect::new(0, 0, 40, 30), &px);
        Ok(())
    })
    .unwrap();
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

fn params() -> Value {
    json!({"shadowAmount": 50})
}

/// Shadows/Highlights is greyed and refused with the reference alert, and nothing changes.
fn assert_refused(s: &mut Session, case: &str) {
    assert!(!s.is_enabled(SH), "{case}: Shadows/Highlights is greyed");
    let before = steps(s);
    let err = s.execute(SH, params()).unwrap_err().to_string();
    assert!(err.contains(SHADOWS_HIGHLIGHTS_UNAVAILABLE), "{case}: {err}");
    assert_eq!(steps(s), before, "{case}: no history state");
}

/// Shadows/Highlights is available and runs, adding one history state.
fn assert_works(s: &mut Session, case: &str) {
    assert!(s.is_enabled(SH), "{case}: Shadows/Highlights is available");
    let before = steps(s);
    s.execute(SH, params()).unwrap_or_else(|e| panic!("{case}: {e}"));
    assert_eq!(steps(s), before + 1, "{case}: one history state");
}

#[test]
fn a_32_bit_rgb_document_refuses_shadows_highlights() {
    assert_refused(&mut doc_at(32), "RGB 32 bit");
}

#[test]
fn indexed_color_and_multichannel_documents_refuse_shadows_highlights() {
    for mode in ["indexedColor", "multichannel"] {
        let mut s = doc();
        s.execute(&format!("image.mode.{mode}"), json!({})).unwrap();
        assert!(!s.is_enabled(SH), "{mode}: Shadows/Highlights is greyed");
        let before = steps(&s);
        let err = s.execute(SH, params()).unwrap_err().to_string();
        assert!(err.contains(SHADOWS_HIGHLIGHTS_UNAVAILABLE), "{mode}: {err}");
        assert_eq!(steps(&s), before, "{mode}: no history state");
    }
}

#[test]
fn a_hidden_pixel_layer_refuses_shadows_highlights() {
    let mut s = doc();
    s.execute("layer.setProps", json!({"visible": false})).unwrap();
    assert_refused(&mut s, "hidden pixel layer");
}

#[test]
fn several_selected_layers_refuse_shadows_highlights() {
    let mut s = doc();
    let background = s.active().unwrap().doc.layers[0].id;
    s.execute("layer.select", json!({"layer": background.0, "mode": "add"})).unwrap();
    assert_eq!(s.active().unwrap().selected_layers().len(), 2);
    assert_refused(&mut s, "two selected layers");
}

#[test]
fn an_empty_layer_stops_with_the_empty_layer_alert() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let before = steps(&s);
    let err = s.execute(SH, params()).unwrap_err().to_string();
    assert!(err.contains(SHADOWS_HIGHLIGHTS_EMPTY), "{err}");
    assert_eq!(steps(&s), before, "no history state");
    paint(&mut s, [1.0, 0.0, 0.0, 1.0]);
    assert_works(&mut s, "painted");
}

/// An empty layer under a floating selection refuses before the float is dropped: dropping it would
/// move the selection and add a Move history state.
#[test]
fn an_empty_layer_refuses_before_a_floating_selection_is_dropped() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    // An empty layer's pixels cannot float (#27188); its mask can.
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    s.execute("select.float", json!({"dx": 1, "target": "mask"})).unwrap();
    let st = s.active().unwrap();
    let (before, revision) = (steps(&s), st.revision);
    let err = s.execute(SH, params()).unwrap_err().to_string();
    assert!(err.contains(SHADOWS_HIGHLIGHTS_EMPTY), "{err}");
    let st = s.active().unwrap();
    assert_eq!((steps(&s), st.revision), (before, revision), "no Move and no adjustment");
    assert!(crate::float_cmds::floating(st).is_some(), "the selection still floats");
}

/// A layer without alpha is opaque wherever it has no tiles: it is never empty, so it is adjusted.
#[test]
fn an_opaque_layer_without_alpha_is_not_empty() {
    for (depth, sample) in [(8, photocraft_color::SampleType::U8), (16, photocraft_color::SampleType::U16)] {
        let mut s = doc_at(depth);
        s.edit("Opaque zero default", |doc, active| {
            *doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap() =
                photocraft_raster::Surface::new(photocraft_color::PixelFormat::new(photocraft_color::ColorMode::Rgb, sample, false));
            Ok(())
        })
        .unwrap();
        assert_works(&mut s, &format!("opaque layer without alpha, {depth} bit"));
    }
}

#[test]
fn shadows_highlights_keeps_working_where_it_worked() {
    assert_works(&mut doc(), "RGB 8 bit");
    assert_works(&mut doc_at(16), "RGB 16 bit");
    for depth in [8, 16] {
        let mut s = doc_at(depth);
        s.execute("image.mode.grayscale", json!({})).unwrap();
        assert_works(&mut s, &format!("Grayscale {depth} bit"));
    }
    for mode in ["cmyk", "lab"] {
        let mut s = doc();
        s.execute(&format!("image.mode.{mode}"), json!({})).unwrap();
        assert_works(&mut s, mode);
    }
    let mut s = doc();
    s.execute("layer.setProps", json!({"locks": {"transparency": true}})).unwrap();
    assert_works(&mut s, "Lock transparent pixels");
    let mut s = doc();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("channel.target", json!({"channel": "mask"})).unwrap();
    assert_works(&mut s, "targeted layer mask");
    let mut s = doc();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    assert!(s.is_enabled(SH), "smart object: Shadows/Highlights is available (as a smart filter)");
    s.execute(SH, params()).unwrap();
}

#[test]
fn locked_pixels_stay_refused() {
    for locks in [json!({"pixels": true}), json!({"all": true})] {
        let mut s = doc();
        s.execute("layer.setProps", json!({"locks": locks})).unwrap();
        let before = steps(&s);
        assert!(s.execute(SH, params()).is_err(), "{locks}: refused");
        assert_eq!(steps(&s), before, "{locks}: no history state");
    }
}

#[test]
fn the_other_adjustments_keep_todays_behaviour() {
    let mut s = doc();
    s.execute("layer.setProps", json!({"visible": false})).unwrap();
    assert!(s.is_enabled("image.adjustments.levels"), "Levels on a hidden layer");
    assert!(s.is_enabled("image.adjustments.replaceColor"), "Replace Color on a hidden layer");
    assert!(s.is_enabled("image.adjustments.levels") && doc_at(32).is_enabled("image.adjustments.levels"), "Levels in 32 bit");
}
