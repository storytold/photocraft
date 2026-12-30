//! #31516: Path Blur's Speed is a percentage of an end point speed of 16 px, and older records keep their pixels.

use photocraft_doc::LayerContent;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

const ID: &str = "filter.blurGallery.pathBlur";
const WIDTH: i32 = 121;

/// One white pixel in the middle of a black document.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": WIDTH, "height": 21, "background": "#000000"})).unwrap();
    s.edit("white pixel", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(Rect::new(60, 10, 61, 11), &[1.0, 1.0, 1.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s
}

/// The pixels the streak covers.
fn covered(s: &Session) -> usize {
    let st = s.active().unwrap();
    let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    surface.read_region(Rect::new(0, 0, WIDTH, 21)).chunks(4).filter(|px| px[0] > 0.0).count()
}

fn streak(params: Value) -> usize {
    let mut s = session();
    s.execute(ID, params).unwrap();
    covered(&s)
}

#[test]
fn speed_is_a_percentage_of_sixteen_pixels() {
    for (percent, pixels) in [(0, 1), (50, 9), (100, 17), (200, 33)] {
        assert_eq!(streak(json!({"speedPercent": percent})), pixels, "{percent} %");
    }
    assert_eq!(streak(json!({})), 9, "a call that names no speed runs with 50 %");
    // The length of the path does not matter.
    assert_eq!(streak(json!({"speedPercent": 100, "startX": 0.4, "endX": 0.6})), 17);
}

#[test]
fn a_percentage_is_whole_and_within_its_range() {
    let mut s = session();
    let mut speed = |percent: f64| s.execute(ID, json!({"speedPercent": percent})).unwrap()["filter"]["paths"][0]["speed"].clone();
    assert_eq!(speed(33.6), speed(34.0));
    assert_ne!(speed(33.4), speed(34.0));
    for outside in [-1, 501] {
        assert!(s.execute(ID, json!({"speedPercent": outside})).is_err(), "{outside}");
    }
}

#[test]
fn a_speed_in_pixels_keeps_its_length() {
    let wide = streak(json!({"speed": 50}));
    assert!(wide > 33, "{wide}");
    let points = json!([[0.2, 0.5], [0.8, 0.5]]);
    assert_eq!(streak(json!({"paths": [{"points": points, "speed": 50}], "speedPercent": 50})), wide, "a path's own speed");
    assert_eq!(streak(json!({"paths": [{"points": points}], "speedPercent": 50})), 9, "a path without one");
}

/// Smart filters and actions made without a speed ran with 50 px.
#[test]
fn an_old_record_without_a_speed_looks_as_it_did() {
    let mut s = session();
    s.execute("filter.convertForSmartFilters", json!({})).unwrap();
    s.execute(ID, json!({"speed": 50})).unwrap();
    let shown = |s: &Session| photocraft_compose::flatten(&s.active().unwrap().doc).into_px();
    let pixels = shown(&s);
    let layer = s.active().unwrap().active_layer.unwrap();
    let recorded = |s: &Session| match &s.active().unwrap().doc.layer(layer).unwrap().content {
        LayerContent::Smart(sm) => sm.smart_filters[0].params.clone(),
        _ => panic!("a smart object"),
    };
    assert_eq!(recorded(&s).get("speedPercent"), None);
    let older = crate::filters::params_for(ID, &json!({})).unwrap();
    assert_eq!(older, crate::filters::params_for(ID, &json!({"speed": 50})).unwrap());
    // A new smart filter holds the percentage it ran with.
    s.execute("edit.undo", json!({})).unwrap();
    s.execute(ID, json!({})).unwrap();
    assert_eq!(recorded(&s)["speedPercent"], json!(50));
    assert_ne!(shown(&s), pixels);
    // An edit that names a speed in pixels alone replaces it.
    s.execute("layer.smartFilter.setParams", json!({"index": 0, "params": {"speed": 50}})).unwrap();
    assert_eq!((recorded(&s).get("speedPercent"), shown(&s)), (None, pixels));
    // Paths named in the same edit have speeds of their own: the percentage stays for one without.
    s.execute("edit.undo", json!({})).unwrap();
    let paths = json!([{"points": [[0.2, 0.5], [0.8, 0.5]]}]);
    s.execute("layer.smartFilter.setParams", json!({"index": 0, "params": {"speed": 50, "paths": paths}})).unwrap();
    assert_eq!(recorded(&s)["speedPercent"], json!(50));

    // An action raises `playing`, a batch or a droplet `batch_depth`.
    for (playing, batch_depth) in [(1, 0), (0, 1)] {
        let mut s = session();
        (s.recording.playing, s.recording.batch_depth) = (playing, batch_depth);
        s.execute(ID, json!({})).unwrap();
        assert_eq!(covered(&s), streak(json!({"speed": 50})), "playing {playing}, batch {batch_depth}");
    }
}

/// A step recorded now without a speed replays with the 50 % it ran with.
#[test]
fn a_new_step_without_a_speed_records_the_percentage() {
    let mut s = session();
    s.execute("actions.record", json!({"name": "Blur"})).unwrap();
    s.execute(ID, json!({})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    let steps = s.execute("actions.get", json!({"action": "Blur"})).unwrap()["steps"].clone();
    assert_eq!(steps[0][1]["speedPercent"], json!(50), "{steps}");
    let mut played = session();
    played.recording.playing = 1;
    played.execute(ID, steps[0][1].clone()).unwrap();
    assert_eq!(covered(&played), covered(&s));
}

/// A smart filter can be given a fraction without the command: it draws the whole percentage as well.
#[test]
fn a_stored_fraction_draws_the_whole_percentage() {
    let params = |percent: f64| crate::filters::params_for(ID, &json!({"speedPercent": percent})).unwrap();
    assert_eq!(params(49.6), params(50.0));
}
