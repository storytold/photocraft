//! Numeric Stroke edits and a synthetic imported effect (#25706).

use super::*;

#[test]
fn stroke_commands_truncate_size_but_round_opacity() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
    s.execute("layer.new.layerFromBackground", json!({})).unwrap();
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

#[test]
fn layer_style_edits_quantize_only_the_stroke_values_they_supply() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
    let mut imported = fresh_effect("stroke").unwrap();
    let Effect::Stroke(stroke) = &mut imported else { panic!("expected stroke") };
    stroke.size = 271.5;
    stroke.common.opacity = 0.336;
    let fx = serde_json::to_value(&imported).unwrap();
    for (entry, expected) in [
        (json!({"kind": "stroke", "fx": fx, "params": {"position": "outside"}}), (271.5, 0.336)),
        (json!({"kind": "stroke", "fx": fx, "params": {"size": 2.6, "opacity": 33.6}}), (2.0, 0.34)),
        (json!({"kind": "stroke", "params": {"size": 300, "opacity": 33.6}}), (250.0, 0.34)),
    ] {
        s.execute("layer.layerStyle.replace", json!({"effects": [entry]})).unwrap();
        let d = s.active().unwrap();
        let layer = d.doc.layer(d.active_layer.unwrap()).unwrap();
        let [Effect::Stroke(stroke)] = layer.effects.items.as_slice() else { panic!("expected one stroke") };
        assert_eq!((stroke.size, stroke.common.opacity), expected, "{entry}");
    }
}

/// The Layer Style dialog's New Style sends an imported stroke's own size with its other values.
#[test]
fn a_style_preset_keeps_the_stroke_size_it_is_given() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
    for (name, size) in [("Scaled", 2.5), ("Wide", 271.5)] {
        s.execute("style.presets.new", json!({"name": name, "effects": [["stroke", {"size": size}]]})).unwrap();
        let style = crate::presets::styles::find_style(&s, &json!({"preset": name}), "test").unwrap();
        let [Effect::Stroke(stroke)] = style.effects.as_slice() else { panic!("expected one stroke") };
        assert_eq!(stroke.size, size as f32, "{name}");
    }
}
