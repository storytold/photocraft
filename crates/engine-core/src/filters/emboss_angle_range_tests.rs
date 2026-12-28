//! Emboss takes angles from -360 to 360 (#29756). The tests compare angles with each other, not with fixed pixels.

use std::sync::Arc;

use photocraft_geom::Rect;
use serde_json::json;

use crate::{EngineError, Session};

const ID: &str = "filter.stylize.emboss";
const SIZE: i32 = 64;

/// A layer that is black on the left and white on the right, under a gray band, so a relief changes with the
/// direction's height as well as with its side.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": SIZE, "height": SIZE})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("pattern", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(Rect::new(0, 0, SIZE / 2, SIZE), &[0.0, 0.0, 0.0, 1.0]);
        surface.fill_rect(Rect::new(SIZE / 2, 0, SIZE, SIZE), &[1.0, 1.0, 1.0, 1.0]);
        surface.fill_rect(Rect::new(0, 0, SIZE, SIZE / 4), &[0.5, 0.5, 0.5, 1.0]);
        Ok(())
    })
    .unwrap();
    s
}

fn embossed(angle: i32, height: i32) -> Vec<f32> {
    let mut s = session();
    s.execute(ID, json!({"angle": angle, "height": height, "amount": 100})).unwrap_or_else(|e| panic!("{angle}: {e}"));
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(Rect::new(0, 0, SIZE, SIZE))
}

#[test]
fn an_angle_past_half_a_turn_is_the_same_direction_one_turn_away() {
    for (angle, same) in [(200, -160), (-200, 160), (359, -1), (-359, 1)] {
        assert!(embossed(angle, 20) == embossed(same, 20), "{angle} is {same}");
    }
    assert!(embossed(200, 20) != embossed(180, 20), "200 is not cut to 180");
    assert!(embossed(200, 20) != embossed(160, 20), "nor mirrored");
}

#[test]
fn a_whole_turn_either_way_is_180_and_not_0() {
    let half = embossed(180, 1);
    for angle in [360, -360] {
        assert!(embossed(angle, 1) == half, "{angle}");
    }
    assert!(embossed(0, 1) != half);
}

#[test]
fn an_angle_past_a_whole_turn_is_refused() {
    let mut s = session();
    let doc = s.active().unwrap().doc.clone();
    for angle in [361, -361] {
        let error = s.execute(ID, json!({ "angle": angle })).unwrap_err();
        assert!(matches!(error, EngineError::BadParams { .. }), "{angle}: {error}");
        assert!(Arc::ptr_eq(&s.active().unwrap().doc, &doc), "{angle}");
    }
}

/// A whole-turn rule applies to the angle as sent, not to its f32 rounding: near 360 an f32 can't tell 359.99999 from 360.
#[test]
fn an_angle_within_f32_rounding_of_a_whole_turn_is_not_a_whole_turn() {
    let run = |angle: f64| {
        let mut s = session();
        s.execute(ID, json!({"angle": angle, "height": 20, "amount": 100})).unwrap();
        let st = s.active().unwrap();
        st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(Rect::new(0, 0, SIZE, SIZE))
    };
    assert!(run(359.99999) == run(-0.00001), "359.99999 is about 0");
    assert!(run(-359.99999) == run(0.00001), "-359.99999 is about 0");
    assert!(run(359.99999) != run(180.0), "not 180");
}
