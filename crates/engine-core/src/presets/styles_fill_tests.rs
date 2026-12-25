use serde_json::json;

#[test]
fn an_effect_only_style_keeps_the_previous_fill() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width":8, "height":8, "background":"transparent"})).unwrap();
    s.execute("style.presets.new", json!({"name":"Tint", "blend":"Multiply", "opacity":50, "fillOpacity":40})).unwrap();
    for (preset, fill) in [("Tint", 0.4), ("Drop Shadow", 0.4), ("Default Style (None)", 1.0)] {
        s.execute("style.presets.apply", json!({"preset":preset})).unwrap();
        let d = s.active().unwrap();
        let layer = d.doc.layer(d.active_layer.unwrap()).unwrap();
        assert!((layer.fill_opacity - fill).abs() < 1e-6, "{preset} gave Fill {}", layer.fill_opacity);
        if preset == "Drop Shadow" {
            assert!(!layer.effects.items.is_empty());
            assert_eq!(layer.blend, photocraft_color::BlendMode::Multiply);
            assert_eq!(layer.opacity, 0.5);
        }
    }
}
