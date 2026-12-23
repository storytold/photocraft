//! Adaptive Wide Angle warps the whole pixel layer whatever is selected (#27516). Lens Correction, the RAW Develop Filter
//! and a smart object's filter still take the selection.

use photocraft_doc::LayerContent;
use photocraft_raster::{Surface, from_rgba};
use serde_json::{Value, json};

use super::{LENS, RAW, WIDE};
use crate::Session;

const W: i32 = 120;
const H: i32 = 80;

/// A document whose active layer (its Background, or a pixel layer above it) shows a coloured grid.
fn session(on_background: bool) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": W, "height": H})).unwrap();
    if !on_background {
        s.execute("layer.new.layer", json!({})).unwrap();
    }
    s.edit("grid", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        for y in 0..H {
            for x in 0..W {
                let v = if x % 12 < 2 || y % 12 < 2 { 0.9 } else { 0.35 };
                surf.write_pixel(x, y, &from_rgba(&fmt, [v, v * 0.9, v * 0.7, 1.0]));
            }
        }
        Ok(())
    })
    .unwrap();
    s
}

/// The left half of the canvas, with `feather` pixels of soft edge.
fn select_left_half(s: &mut Session, feather: u32) {
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": W / 2, "height": H, "feather": feather})).unwrap();
}

fn wide(s: &mut Session) {
    s.execute(WIDE, json!({"model": "perspective", "scale": 60})).unwrap();
}

fn pixels(s: &Session) -> Surface {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().clone()
}

fn selection(s: &Session) -> Option<Surface> {
    s.active().unwrap().doc.selection.clone()
}

/// The pixels of the active layer that differ from `before`, on the left and on the right of the canvas' middle.
fn changed(s: &Session, before: &Surface) -> (usize, usize) {
    let now = pixels(s);
    let count = |xs: std::ops::Range<i32>| xs.flat_map(|x| (0..H).map(move |y| (x, y))).filter(|&(x, y)| now.rgba(x, y) != before.rgba(x, y)).count();
    (count(0..W / 2), count(W / 2..W))
}

#[test]
fn a_selection_does_not_change_the_result_on_a_pixel_layer() {
    let mut whole = session(false);
    wide(&mut whole);
    for feather in [0, 8] {
        let mut s = session(false);
        let before = pixels(&s);
        select_left_half(&mut s, feather);
        let selected = selection(&s);
        let steps = s.active().unwrap().history.past_len();
        wide(&mut s);
        assert!(pixels(&s) == pixels(&whole), "feather {feather}: the corner outside the selection is {:?}", pixels(&s).rgba(W - 2, 2));
        assert!(selected.is_some() && selection(&s) == selected, "feather {feather}: the selection stays");
        assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "feather {feather}: one undo step");
        s.undo();
        assert!(pixels(&s) == before, "feather {feather}: undo brings the layer back");
    }
}

#[test]
fn a_selected_background_still_becomes_layer_0_and_is_warped_whole() {
    let mut s = session(true);
    select_left_half(&mut s, 0);
    wide(&mut s);
    let st = s.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    assert_eq!(layer.name, "Layer 0");
    let alpha = |x: i32| layer.surface().unwrap().rgba(x, 2)[3];
    assert_eq!((alpha(2), alpha(W - 3)), (0.0, 0.0), "both corners are exposed");
}

#[test]
fn a_set_of_colour_channels_leaves_the_other_channels_alone() {
    // With a selection it was not measured, so there the selection still limits the change.
    for select in [false, true] {
        let mut s = session(false);
        let before = pixels(&s);
        if select {
            select_left_half(&mut s, 0);
        }
        s.execute("channel.target", json!({"colors": [0, 2]})).unwrap();
        wide(&mut s);
        let now = pixels(&s);
        for (x, y) in (0..W).flat_map(|x| (0..H).map(move |y| (x, y))) {
            let ([_, g0, _, a0], [_, g1, _, a1]) = (before.rgba(x, y), now.rgba(x, y));
            assert_eq!((g1, a1), (g0, a0), "selected: {select}, ({x},{y})");
        }
        let (left, right) = changed(&s, &before);
        assert!(left > 0, "selected: {select}");
        assert_eq!(right > 0, !select, "selected: {select}: {right} pixels changed on the right");
    }
}

#[test]
fn a_smart_object_still_hands_the_selection_to_the_smart_filter() {
    let mut s = session(false);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let before = pixels(&s);
    select_left_half(&mut s, 0);
    wide(&mut s);
    let st = s.active().unwrap();
    let LayerContent::Smart(smart) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a smart object") };
    let mask = &smart.filter_mask.as_ref().expect("the selection becomes the filter mask").surface;
    assert_eq!((mask.sample_channel(10, 40, 0), mask.sample_channel(W - 10, 40, 0)), (1.0, 0.0));
    let (left, right) = changed(&s, &before);
    assert!(left > 0 && right == 0, "{left} changed on the left, {right} on the right");
}

#[test]
fn lens_correction_and_the_raw_develop_filter_still_stay_inside_the_selection() {
    let calls: [(&str, Value); 2] = [(LENS, json!({"distortion": 60})), (RAW, json!({"exposure": -1.0}))];
    for (command, params) in calls {
        let mut s = session(false);
        let before = pixels(&s);
        select_left_half(&mut s, 0);
        s.execute(command, params).unwrap();
        let (left, right) = changed(&s, &before);
        assert!(left > 0 && right == 0, "{command}: {left} changed on the left, {right} on the right");
    }
}
