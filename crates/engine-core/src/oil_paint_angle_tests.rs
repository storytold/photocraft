//! #31306: Oil Paint's Angle runs from -360 to 360; one beyond half a turn is the same light one full turn away.

use serde_json::{Value, json};

use crate::actions_cmds::{Action, ActionStep, ActionsExt};

const OIL_PAINT: &str = "filter.stylize.oilPaint";

/// The pixels of a picture with an edge, painted with the light from `angle`.
fn painted(depth: u32, angle: Value) -> Vec<u32> {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32, "background": "white", "depth": depth})).unwrap();
    s.edit("Shape", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(photocraft_geom::Rect::from_xywh(6, 8, 18, 14), &[0.2, 0.4, 0.6, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute(OIL_PAINT, json!({"angle": angle, "shine": 5})).unwrap();
    let st = s.active().unwrap();
    let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    surface.read_region(photocraft_geom::Rect::new(0, 0, 32, 32)).into_iter().map(f32::to_bits).collect()
}

#[test]
fn an_angle_past_half_a_turn_is_the_light_one_full_turn_away() {
    for depth in [8, 32] {
        let light = painted(depth, json!(-60));
        assert!(painted(depth, json!(300)) == light, "300 at {depth} bits");
        assert!(painted(depth, json!(120)) != light, "the light comes from the other side");
        assert!(painted(depth, json!(-300)) == painted(depth, json!(60)), "-300 at {depth} bits");
        assert!(painted(depth, json!(360)) == painted(depth, json!(0)) && painted(depth, json!(-360)) == painted(depth, json!(0)));
    }
}

#[test]
fn the_command_refuses_an_angle_past_a_whole_turn() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    for angle in [361, -361, 999] {
        let steps = s.active().unwrap().history.entries().len();
        assert!(s.execute(OIL_PAINT, json!({"angle": angle})).is_err(), "{angle}");
        assert_eq!(s.active().unwrap().history.entries().len(), steps);
    }
}

#[test]
fn a_recording_rejects_non_whole_angles_and_round_trips_a_whole_angle() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    s.execute("actions.record", json!({"name": "Paint"})).unwrap();
    let steps = s.active().unwrap().history.entries().len();
    for angle in [json!(300.5), json!(-300.5), json!(12.5), json!("300"), Value::Null] {
        let err = s.execute(OIL_PAINT, json!({"angle": angle})).unwrap_err();
        assert!(err.to_string().contains("whole number"), "{angle}: {err}");
        assert_eq!(s.active().unwrap().history.entries().len(), steps);
    }
    s.execute(OIL_PAINT, json!({"angle": 300.0})).unwrap();
    assert_eq!(s.execute("actions.stop", json!({})).unwrap()["steps"], 1);
    let saved = s.execute("actions.save", json!({"action": "Paint"})).unwrap();
    let bytes = photocraft_paint::tile::b64_decode(saved["data"].as_str().unwrap()).unwrap();
    let imported = crate::atn_cmds::import(&bytes).unwrap();
    let steps = &imported.actions[0].steps;
    assert_eq!(steps.len(), 1);
    assert_eq!(steps[0].params["angle"].as_f64(), Some(300.0));
}

#[test]
fn legacy_native_actions_and_droplets_with_fractional_angles_still_play() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    let params = json!({"angle": 12.5});
    s.actions_mut().list.push(Action::new("Paint", vec![ActionStep::new(OIL_PAINT, params.clone())])).unwrap();
    let played = s.execute("actions.play", json!({"action": "Paint"})).unwrap();
    assert_eq!(played["ran"], 1, "{played}");
    assert_eq!(s.actions().list.action(0).unwrap().steps[0].params, params);

    let droplet = json!({"photocraftDroplet": 1, "action": {"steps": [[OIL_PAINT, params]]}});
    let steps = crate::automate_cmds::parse_action(&droplet, "batch --actions").unwrap();
    let (id, params) = &steps[0];
    assert_eq!(params["angle"].as_f64(), Some(13.0));
    s.execute(id, params.clone()).unwrap();
}
