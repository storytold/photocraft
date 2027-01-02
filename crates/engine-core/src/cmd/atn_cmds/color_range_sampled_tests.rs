//! #26964: Color Range's Sampled Colors as a Lab box, in the command, in action files and in recorded steps.

use photocraft_geom::Rect;

use super::descriptors::{desc, long};
use super::fields::Mapped;
use super::steps_direct_adjustments::lab_to;
use super::steps_image::{color_range_from, color_range_to};
use super::{D, Descriptor, Value, json};
use crate::Session;

const CMD: &str = "select.colorRange";

/// The measured picture: a gray ramp, column x has the value x. `flipped`: it falls instead.
fn ramp(flipped: bool) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 256, "height": 4, "background": "white"})).unwrap();
    s.edit("ramp", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let white = surface.pixel(0, 0);
        for x in 0..256 {
            let gray = if flipped { 255 - x } else { x } as f32 / 255.0;
            let px: Vec<f32> = white.iter().enumerate().map(|(c, v)| if c < 3 { gray } else { *v }).collect();
            surface.fill_rect(Rect::new(x, 0, x + 1, 4), &px);
        }
        Ok(())
    })
    .unwrap();
    s
}

/// The selection's levels along the ramp.
fn levels(s: &Session) -> Vec<i32> {
    let selection = s.active().unwrap().doc.selection.clone().expect("a selection");
    (0..256).map(|x| (selection.pixel(x, 1)[0] * 255.0).round() as i32).collect()
}

fn selected(params: Value) -> Vec<i32> {
    let mut s = ramp(false);
    s.execute(CMD, params).unwrap();
    levels(&s)
}

fn boxed(fuzziness: i32) -> Value {
    json!({"labMinimum": [30, 0, 0], "labMaximum": [70, 0, 0], "fuzziness": fuzziness})
}

/// A step as the reference application writes it.
fn native(fuzziness: f64, invert: bool) -> Descriptor {
    let d = desc("null").with("Fzns", long(fuzziness)).with("Mnm ", lab_to([30.0, 0.0, 0.0])).with("Mxm ", lab_to([70.0, 0.0, 0.0]));
    if invert { d.with("Invr", D::Boolean(true)) } else { d }.with("colorModel", D::Integer(0))
}

fn imported(d: &Descriptor) -> Option<Value> {
    match color_range_from(d) {
        Mapped::Steps(steps) => {
            assert!(steps.len() == 1 && steps[0].0 == CMD, "{steps:?}");
            Some(steps[0].1.clone())
        }
        Mapped::Unsupported { .. } | Mapped::UnsupportedReason { .. } => None,
    }
}

#[test]
fn the_box_selects_what_was_measured() {
    let sharp = selected(boxed(0));
    assert_eq!([68, 72, 172, 176].map(|x: usize| sharp[x]), [0, 255, 255, 0]);
    let soft = selected(boxed(40));
    let dark = (40..=68).step_by(4).zip([8, 32, 72, 115, 174, 217, 240, 254]);
    let light = (176..=212).step_by(4).zip([250, 235, 210, 184, 141, 92, 54, 32, 11, 1]);
    for (x, level) in dark.chain(light) {
        assert!((soft[x] - level).abs() <= 12, "x {x}: {} for {level}", soft[x]);
    }
}

#[test]
fn a_wrong_box_is_refused_and_changes_nothing() {
    for wrong in [
        json!({"labMinimum": [30, 0, 0]}),
        json!({"labMaximum": [70, 0, 0]}),
        json!({"labMinimum": [30, 0], "labMaximum": [70, 0, 0]}),
        json!({"labMinimum": [70, 0, 0], "labMaximum": [30, 0, 0]}),
        // The wrong way round by less than the stored precision.
        json!({"labMinimum": [30.0000001, 0, 0], "labMaximum": [30, 0, 0]}),
        json!({"labMinimum": [30, 0, 0], "labMaximum": [70, 0, 0], "color": "#808080"}),
        json!({"labMinimum": [30, 0, 0], "labMaximum": [70, 0, 0], "points": [[5, 1]]}),
        json!({"labMinimum": [30, 0, 0], "labMaximum": [70, 0, 0], "localized": true}),
        json!({"labMinimum": [30, 0, 0], "labMaximum": [70, 0, 0], "select": "reds"}),
    ] {
        let mut s = ramp(false);
        let before = s.active().unwrap().history.past_len();
        assert!(s.execute(CMD, wrong.clone()).is_err(), "{wrong}");
        let st = s.active().unwrap();
        assert!(st.doc.selection.is_none() && st.history.past_len() == before, "{wrong}");
    }
}

#[test]
fn a_native_step_plays_as_the_command_and_is_written_back_unchanged() {
    for invert in [false, true] {
        let d = native(40.0, invert);
        let params = imported(&d).expect("a step that plays");
        let mut same = boxed(40);
        if invert {
            same["invert"] = json!(true);
        }
        assert_eq!(selected(params.clone()), selected(same));
        assert_eq!(color_range_to(CMD, &params), Some(d));
    }
    assert_eq!(imported(&native(500.0, false)).unwrap()["fuzziness"], json!(200));
    assert_eq!(imported(&native(-5.0, false)).unwrap()["fuzziness"], json!(0));
}

#[test]
fn what_a_step_cannot_hold_stays_unsupported() {
    let lab = |l: f64| lab_to([l, 0.0, 0.0]);
    let head = || desc("null").with("Fzns", long(40.0)).with("Mnm ", lab(30.0));
    for d in [
        head().with("colorModel", D::Integer(0)),
        head().with("Mxm ", lab(20.0)).with("colorModel", D::Integer(0)),
        head().with("Mxm ", lab(70.0)).with("colorModel", D::Integer(1)),
        head().with("Mxm ", lab(70.0)),
        head().with("Mxm ", lab(70.0)).with("Invr", D::Boolean(false)).with("colorModel", D::Integer(0)),
    ] {
        assert_eq!(imported(&d), None, "{d:?}");
    }
    for (key, value) in [("mode", json!("add")), ("sampleAllLayers", json!(false)), ("fuzziness", json!(12.5))] {
        let mut p = boxed(40);
        p[key] = value;
        assert_eq!(color_range_to(CMD, &p), None, "{key}");
    }
}

/// Records Color Range with `params` on the ramp; the selection it made and the parameters the action keeps.
fn recorded(params: Value) -> (Vec<i32>, Value) {
    let mut s = ramp(false);
    s.execute("actions.record", json!({"name": "Pick"})).unwrap();
    s.execute(CMD, params).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    let steps = s.execute("actions.get", json!({"action": "Pick"})).unwrap()["steps"].clone();
    assert_eq!((steps.as_array().map(Vec::len), &steps[0][0]), (Some(1), &json!(CMD)), "{steps}");
    (levels(&s), steps[0][1].clone())
}

#[test]
fn recorded_clicks_keep_their_colours_and_not_their_places() {
    let clicks = json!({"select": "sampledColors", "invert": false, "fuzziness": 20, "points": [[90, 1], [140, 1]], "subtractPoints": [[88, 1]], "order": ["+", "+", "-"]});
    let (picked, kept) = recorded(clicks);
    assert!(["points", "subtractPoints", "order"].iter().all(|key| kept.get(*key).is_none()), "{kept}");
    assert_eq!(selected(kept.clone()), picked, "on the same picture");
    assert!(color_range_to(CMD, &kept).is_some(), "{kept}");
    // On the mirrored picture the colours stand on the other side.
    let mut other = ramp(true);
    other.execute(CMD, kept).unwrap();
    assert!(levels(&other).iter().rev().eq(picked.iter()));
}

/// A subtracted click leaves the box between two steps of the Lab grid, and the step selects the same at any fuzziness.
#[test]
fn a_subtracted_click_replays_as_it_was() {
    // At 1e-9 the lower edge at black is just above zero, and the recording must leave it there. At 0.001 the edge moves
    // less than a thousandth off its step. The last one ends at L 88, between two steps of the grid but with no more than
    // two decimals.
    for (fuzziness, points, subtracted) in [(1e-9, [0, 255], 0), (0.001, [90, 140], 90), (1.0, [90, 140], 90), (40.0, [90, 140], 90), (51.0, [0, 226], 255)] {
        let points = points.map(|x| [x, 1]);
        let (picked, kept) = recorded(json!({"fuzziness": fuzziness, "points": points, "subtractPoints": [[subtracted, 1]]}));
        assert_eq!(selected(kept.clone()), picked, "{kept}");
        // Also after a way through an action file, which holds whole fuzziness only.
        if f64::fract(fuzziness) == 0.0 {
            let Some(Mapped::Steps(steps)) = color_range_to(CMD, &kept).map(|d| color_range_from(&d)) else { panic!("{kept}") };
            assert_eq!(selected(steps[0].1.clone()), picked, "{steps:?}");
        }
    }
}

/// A 16-bit ramp of 200 columns, a few steps of the 16-bit scale apart, around mid gray.
fn fine_ramp() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 4, "depth": 16, "background": "white"})).unwrap();
    s.edit("ramp", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let white = surface.pixel(0, 0);
        for x in 0..200 {
            let gray = 0.5 + x as f32 * 3.0 / 65535.0;
            let px: Vec<f32> = white.iter().enumerate().map(|(c, v)| if c < 3 { gray } else { *v }).collect();
            surface.fill_rect(Rect::new(x, 0, x + 1, 4), &px);
        }
        Ok(())
    })
    .unwrap();
    s
}

/// Outside 8-bit documents the recorded box keeps the samples' exact edges, so that the step selects what the clicks did.
#[test]
fn a_recorded_click_in_a_16_bit_document_replays_as_it_was() {
    for fuzziness in [0.0, 0.001, 1.0, 5.0, 10.0] {
        for click in [[37, 1], [101, 1], [163, 1]] {
            let params = json!({"fuzziness": fuzziness, "points": [click]});
            let mut s = fine_ramp();
            s.execute("actions.record", json!({"name": "Pick"})).unwrap();
            s.execute(CMD, params).unwrap();
            s.execute("actions.stop", json!({})).unwrap();
            let steps = s.execute("actions.get", json!({"action": "Pick"})).unwrap()["steps"].clone();
            let kept = steps[0][1].clone();
            assert!(kept.get("points").is_none() && kept.get("labMinimum").is_some(), "{kept}");
            let live = levels_of(&s, 200);
            let mut replayed = fine_ramp();
            replayed.execute(CMD, kept.clone()).unwrap();
            assert_eq!(levels_of(&replayed, 200), live, "fuzziness {fuzziness}, click {click:?}: {kept}");
        }
    }
}

/// The selection's levels along the first `width` columns.
fn levels_of(s: &Session, width: i32) -> Vec<i32> {
    let selection = s.active().unwrap().doc.selection.clone().expect("a selection");
    (0..width).map(|x| (selection.pixel(x, 1)[0] * 255.0).round() as i32).collect()
}

#[test]
fn a_localized_selection_is_recorded_as_before() {
    let localized = json!({"points": [[90, 1]], "localized": true, "range": 50, "fuzziness": 20});
    assert_eq!(recorded(localized.clone()).1, localized);
}
