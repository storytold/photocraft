//! Numeric Stroke edits and a synthetic imported effect (#25706).

use super::*;

#[test]
fn stroke_commands_truncate_size_but_round_opacity() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
    for (size, expected) in [(-5.0, 1.0), (0.0, 1.0), (2.6, 2.0), (3.5, 3.0), (251.0, 250.0)] {
        s.execute("layer.layerStyle.stroke", json!({"size": size, "opacity": 33.6})).unwrap();
        let d = s.active().unwrap();
        let layer = d.doc.layer(d.active_layer.unwrap()).unwrap();
        let [Effect::Stroke(stroke)] = layer.effects.items.as_slice() else { panic!("expected one stroke") };
        assert_eq!(stroke.size, expected, "size {size}");
        assert_eq!(stroke.common.opacity, 0.34);
    }
}

#[test]
fn changing_stroke_position_preserves_imported_size_and_opacity() {
    let mut effect = fresh_effect("stroke").unwrap();
    let Effect::Stroke(stroke) = &mut effect else { panic!("expected stroke") };
    stroke.size = 271.5;
    stroke.common.opacity = 0.336;
    overlay_effect(&mut effect, &json!({"position": "outside"}));
    let Effect::Stroke(stroke) = effect else { panic!("expected stroke") };
    assert_eq!(stroke.position, StrokePosition::Outside);
    assert_eq!((stroke.size, stroke.common.opacity), (271.5, 0.336));
}
