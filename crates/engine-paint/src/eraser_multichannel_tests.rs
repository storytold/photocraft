//! #17684: the Eraser works in an 8-bit Multichannel document. With every channel targeted it
//! writes the background colour's one grey into each ink channel (RGB 0,200,0 gives 153, 255,0,0
//! gives 107, 0,0,255 gives 51), blends a soft dab per channel, and is one "Eraser" history step.
//! One targeted channel still takes the stroke alone, and a Brush stroke is still refused.

use serde_json::{Value, json};

use photocraft_engine_core::channel_cmds::ChannelTarget;

use crate::Session;

fn rgb(c: [u8; 3]) -> [f32; 4] {
    [f32::from(c[0]) / 255.0, f32::from(c[1]) / 255.0, f32::from(c[2]) / 255.0, 1.0]
}

/// A 40x40 RGB document with a red-ish fill, converted to Multichannel (Cyan, Magenta, Yellow).
fn session(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 40, "mode": "rgb", "depth": depth, "background": "white"})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#336699"})).unwrap();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    s
}

fn erase(extra: Value) -> Value {
    let mut p = json!({"points": [[20, 20]], "size": 13, "hardness": 1.0, "opacity": 1.0, "flow": 1.0, "erase": true, "seed": 5});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    p
}

/// The tone (0..255, 255 = no ink) of every ink channel at (x, y).
fn tones(s: &Session, x: i32, y: i32) -> Vec<i32> {
    let st = s.active().unwrap();
    st.doc.channels.iter().filter(|c| c.spot.is_some()).map(|c| ((1.0 - c.surface.rgba(x, y)[0]) * 255.0).round() as i32).collect()
}

fn erased_with(bg: [u8; 3]) -> Vec<i32> {
    let mut s = session(8);
    s.tools.background = rgb(bg);
    s.execute("paint.stroke", erase(json!({}))).unwrap();
    tones(&s, 20, 20)
}

#[test]
fn every_ink_takes_the_background_grey() {
    for (bg, want) in [([255, 255, 255], 255), ([0, 0, 0], 0), ([0, 200, 0], 153), ([255, 0, 0], 107), ([0, 0, 255], 51), ([128, 128, 128], 105)] {
        let got = erased_with(bg);
        assert!(got.len() == 3 && got.iter().all(|v| (v - want).abs() <= 1), "background {bg:?}: want {want} in every ink, got {got:?}");
    }
}

#[test]
fn the_stroke_is_one_eraser_step_and_stays_off_the_stroke_untouched() {
    let mut s = session(8);
    let before = tones(&s, 2, 2);
    s.tools.background = rgb([0, 200, 0]);
    s.execute("paint.stroke", erase(json!({}))).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.history.entries().last().map(String::as_str), Some("Eraser"));
    assert_eq!(tones(&s, 2, 2), before, "far from the dab nothing changes");
    assert_ne!(tones(&s, 20, 20), before);
}

#[test]
fn a_soft_dab_blends_the_grey_per_channel() {
    let mut s = session(8);
    let before = tones(&s, 20, 20);
    s.tools.background = rgb([0, 0, 0]);
    s.execute("paint.stroke", erase(json!({"opacity": 0.5}))).unwrap();
    let after = tones(&s, 20, 20);
    for (b, a) in before.iter().zip(&after) {
        assert!(*a < *b && *a > 0, "half opacity lands between the old tone {b} and 0, got {a}");
    }
}

#[test]
fn the_pencil_eraser_and_block_mode_erase_too() {
    for extra in [json!({}), json!({"block": true})] {
        let mut s = session(8);
        s.tools.background = rgb([0, 0, 0]);
        s.execute("paint.pencil", erase(extra.clone())).unwrap();
        assert_eq!(tones(&s, 20, 20), vec![0, 0, 0], "{extra}");
    }
}

#[test]
fn one_targeted_channel_changes_alone() {
    let mut s = session(8);
    let before = tones(&s, 20, 20);
    s.tools.background = rgb([0, 0, 0]);
    s.execute("paint.stroke", erase(json!({"target": {"channel": 1}}))).unwrap();
    let after = tones(&s, 20, 20);
    assert_eq!((after[0], after[2]), (before[0], before[2]));
    assert_ne!(after[1], before[1]);
}

#[test]
fn a_brush_stroke_is_still_refused_and_changes_nothing() {
    let mut s = single_ink_session();
    let (before, steps) = (tones(&s, 20, 20), s.active().unwrap().history.past_len());
    let err = s.execute("paint.stroke", erase(json!({"erase": false}))).unwrap_err();
    assert!(err.to_string().contains("Multichannel"), "{err}");
    assert_eq!(tones(&s, 20, 20), before);
    assert_eq!(s.active().unwrap().history.past_len(), steps);
}

#[test]
fn sixteen_bit_keeps_the_refusal() {
    let mut s = session(16);
    assert!(s.execute("paint.stroke", erase(json!({}))).is_err());
}

#[test]
fn symmetry_is_refused_not_ignored() {
    let mut s = session(8);
    let before = tones(&s, 20, 20);
    s.execute("paint.setSymmetry", json!({"mode": "vertical"})).unwrap();
    let err = s.execute("paint.stroke", erase(json!({}))).unwrap_err();
    assert!(err.to_string().contains("Symmetry"), "{err}");
    assert_eq!(tones(&s, 20, 20), before);
    s.execute("paint.symmetryDisable", json!({})).unwrap();
    s.execute("paint.stroke", erase(json!({}))).unwrap();
}

/// The document an imported Multichannel PSD gives: inks and no layer rows to name.
fn layerless() -> Session {
    let mut s = session(8);
    s.edit("no layers", |doc, _| {
        doc.layers = Vec::new().into();
        Ok(())
    })
    .unwrap();
    s.active_mut().unwrap().set_active_layer(None);
    s
}

#[test]
fn a_document_without_layers_erases_its_inks() {
    let mut s = layerless();
    let before = tones(&s, 20, 20);
    s.tools.background = rgb([0, 0, 0]);
    s.execute("paint.stroke", erase(json!({}))).unwrap();
    assert_eq!(tones(&s, 20, 20), vec![0, 0, 0]);
    assert_ne!(before, vec![0, 0, 0]);
    assert_eq!(s.active().unwrap().history.entries().last().map(String::as_str), Some("Eraser"));
}

#[test]
fn color_dynamics_does_not_tint_the_erased_inks() {
    let mut s = session(8);
    s.tools.background = rgb([0, 0, 0]);
    s.execute("paint.stroke", erase(json!({"brush": {"colorDynamics": {"enabled": true, "purity": 1.0}}}))).unwrap();
    assert_eq!(tones(&s, 20, 20), vec![0, 0, 0], "a black background erases every ink to its full density");
}

#[test]
fn a_filled_brush_region_is_refused_like_any_brush_stroke() {
    let mut s = single_ink_session();
    let (before, steps) = (tones(&s, 20, 20), s.active().unwrap().history.past_len());
    let fill = json!({"points": [[5, 5], [35, 5], [20, 35]], "fill": true, "erase": false, "opacity": 1.0, "hardness": 1.0});
    let err = s.execute("paint.stroke", fill).unwrap_err();
    assert!(err.to_string().contains("Multichannel"), "{err}");
    assert_eq!(tones(&s, 20, 20), before);
    assert_eq!(s.active().unwrap().history.past_len(), steps);
}

#[test]
fn an_erase_fill_is_refused_and_changes_nothing() {
    for mut s in [session(8), layerless()] {
        let (before, steps) = (tones(&s, 20, 20), s.active().unwrap().history.past_len());
        let fill = json!({"points": [[5, 5], [35, 5], [20, 35]], "fill": true, "erase": true, "opacity": 1.0, "hardness": 1.0});
        let err = s.execute("paint.stroke", fill).unwrap_err();
        assert!(err.to_string().contains("Multichannel"), "{err}");
        assert_eq!(tones(&s, 20, 20), before);
        assert_eq!(s.active().unwrap().history.past_len(), steps);
    }
}

#[test]
fn the_live_preview_does_not_draw_the_eraser_on_a_layer() {
    for s in [session(8), layerless()] {
        let err = super::LiveStroke::begin(&s, &erase(json!({}))).err().expect("an ink Eraser stroke has no live preview");
        assert!(err.to_string().contains("Multichannel"), "{err}");
    }
}

#[test]
fn a_colour_component_target_erases_only_those_inks() {
    for (target, hit) in [(json!({"color": 1}), [false, true, false]), (json!({"colors": [0, 2]}), [true, false, true])] {
        let mut s = session(8);
        let before = tones(&s, 20, 20);
        s.tools.background = rgb([0, 0, 0]);
        s.execute("paint.stroke", erase(json!({"target": target}))).unwrap();
        let after = tones(&s, 20, 20);
        for (k, hit) in hit.into_iter().enumerate() {
            assert_eq!(after[k] != before[k], hit, "ink {k} for {target}");
        }
    }
}

#[test]
fn pattern_preview_wraps_eraser_on_selected_inks_and_pixels() {
    for (wrap, point) in [(false, [1, 20]), (true, [1, 20]), (true, [81, -20])] {
        let mut s = layerless();
        let edge = tones(&s, 39, 20);
        let outside = tones(&s, 39, 17);
        let start = tones(&s, 0, 20);
        s.tools.background = rgb([0, 0, 0]);
        s.execute("select.rect", json!({"x": 36, "y": 18, "width": 4, "height": 4})).unwrap();
        s.execute("paint.stroke", erase(json!({"points": [point], "size": 12, "wrap": wrap, "target": {"color": 1}}))).unwrap();
        let after = tones(&s, 39, 20);
        assert_eq!(after[1] < edge[1], wrap, "opposite edge for wrap={wrap}, point={point:?}");
        assert_eq!((after[0], after[2]), (edge[0], edge[2]), "unselected inks");
        assert_eq!(tones(&s, 39, 17), outside, "outside the pixel selection");
        assert_eq!(tones(&s, 0, 20), start, "the starting edge is not selected");
    }
}

#[test]
fn build_up_is_refused_not_ignored() {
    let mut s = session(8);
    let before = tones(&s, 20, 20);
    let err = s.execute("paint.stroke", erase(json!({"brush": {"buildUp": true, "buildUpRate": 50}}))).unwrap_err();
    assert!(err.to_string().contains("Build-up"), "{err}");
    assert_eq!(tones(&s, 20, 20), before);
    s.execute("paint.stroke", erase(json!({"brush": {"buildUp": false}}))).unwrap();
}

/// An 8-bit document of `mode` converted to Multichannel: one ink per component of the mode.
fn session_in(mode: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 40, "mode": mode, "depth": 8, "background": "white"})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#336699"})).unwrap();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    s
}

/// A one-ink Multichannel document keeps the legacy Composite target, which reaches the paint guard.
fn single_ink_session() -> Session {
    let mut s = session_in("grayscale");
    assert_eq!(tones(&s, 20, 20).len(), 1, "Grayscale converts to one ink");
    s.execute("channel.target.composite", json!({})).unwrap();
    let view = &s.active().unwrap().channel_view;
    assert_eq!(view.target, ChannelTarget::Composite);
    assert!(!view.all_inks);
    s
}

#[test]
fn a_colour_target_is_checked_against_the_ink_count() {
    for (mode, inks) in [("grayscale", 1usize), ("cmyk", 4)] {
        let last = inks - 1;
        let mut everything = session_in(mode);
        let before = tones(&everything, 20, 20);
        assert_eq!(before.len(), inks, "{mode}: one ink per component");
        everything.tools.background = rgb([0, 0, 0]);
        everything.execute("paint.stroke", erase(json!({}))).unwrap();
        let all = tones(&everything, 20, 20);
        assert_ne!(all, before, "{mode}: the all-ink stroke changes something");

        // The last ink alone: an index the RGB stand-in format has no component for in four inks.
        let mut s = session_in(mode);
        s.tools.background = rgb([0, 0, 0]);
        s.execute("paint.stroke", erase(json!({"target": {"color": last}}))).unwrap();
        let after = tones(&s, 20, 20);
        for k in 0..inks {
            let want = if k == last { all[k] } else { before[k] };
            assert_eq!(after[k], want, "{mode}: ink {k}");
        }

        // One past the last ink names nothing: refused, with the inks as they were.
        let mut s = session_in(mode);
        s.tools.background = rgb([0, 0, 0]);
        let err = s.execute("paint.stroke", erase(json!({"target": {"color": inks}}))).unwrap_err();
        assert!(err.to_string().contains("out of range"), "{mode}: {err}");
        assert_eq!(tones(&s, 20, 20), before, "{mode}: nothing changed");
    }
}
