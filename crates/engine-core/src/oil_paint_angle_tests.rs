//! #31306: Oil Paint's Angle runs from -360 to 360; one beyond half a turn is the same light one full turn away.

use serde_json::{Value, json};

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
