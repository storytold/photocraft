use serde_json::json;

use crate::presets::PresetsExt;

/// A settings file holds the whole style list once it differs from the built-in set, and the
/// Default Style (None) that earlier versions saved there carries no Fill.
#[test]
fn a_saved_default_style_without_a_fill_still_resets_it() {
    let mut s = crate::session();
    s.load_saved_presets_json(json!({"styles": [{"name":"Basics", "items":[{"name":"Default Style (None)", "effects":[]}]}]}));
    s.execute("file.new", json!({"width":8, "height":8, "background":"transparent"})).unwrap();
    s.execute("style.presets.new", json!({"name":"Tint", "fillOpacity":40})).unwrap();
    s.execute("style.presets.apply", json!({"preset":"Tint"})).unwrap();
    s.execute("style.presets.apply", json!({"preset":"Default Style (None)"})).unwrap();
    let d = s.active().unwrap();
    assert_eq!(d.doc.layer(d.active_layer.unwrap()).unwrap().fill_opacity, 1.0);
}

#[test]
fn a_numbered_or_renamed_default_style_resets_fill_and_a_users_empty_style_does_not() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width":8, "height":8, "background":"transparent"})).unwrap();
    s.execute("style.presets.new", json!({"name":"Tint", "fillOpacity":40})).unwrap();
    s.execute("style.presets.new", json!({"name":"Empty", "includeBlending":false, "effects":[]})).unwrap();
    s.execute("style.presets.new", json!({"name":"Default Style (None)", "includeBlending":false, "effects":[]})).unwrap();
    s.execute("style.presets.edit", json!({"action":"rename", "preset":"Default Style (None)", "name":"Clear"})).unwrap();
    s.execute("style.presets.edit", json!({"action":"rename", "preset":"Empty", "name":"Still Empty"})).unwrap();
    for (preset, fill) in [("Tint", 0.4), ("Still Empty", 0.4), ("Clear", 1.0), ("Tint", 0.4), ("Default Style (None) 2", 1.0)] {
        s.execute("style.presets.apply", json!({"preset":preset})).unwrap();
        let d = s.active().unwrap();
        let layer = d.doc.layer(d.active_layer.unwrap()).unwrap();
        assert!((layer.fill_opacity - fill).abs() < 1e-6, "{preset} gave Fill {}", layer.fill_opacity);
    }
}

/// A style of an older library can have a space after the name: renamed by that exact name, it still resets Fill.
#[test]
fn a_default_style_with_a_space_after_its_name_keeps_its_reset_when_renamed() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width":8, "height":8, "background":"transparent"})).unwrap();
    s.execute("style.presets.new", json!({"name":"Tint", "fillOpacity":40})).unwrap();
    s.execute("style.presets.new", json!({"name":"Old", "includeBlending":false, "effects":[]})).unwrap();
    let spaced = "Default Style (None) ";
    s.presets_mut().styles.iter_mut().flat_map(|g| &mut g.items).find(|style| style.name == "Old").unwrap().name = spaced.into();
    s.execute("style.presets.edit", json!({"action":"rename", "preset":spaced, "name":"Clear"})).unwrap();
    for (preset, fill) in [("Tint", 0.4), ("Clear", 1.0)] {
        s.execute("style.presets.apply", json!({"preset":preset})).unwrap();
        let d = s.active().unwrap();
        let got = d.doc.layer(d.active_layer.unwrap()).unwrap().fill_opacity;
        assert!((got - fill).abs() < 1e-6, "{preset} gave Fill {got}");
    }
}

#[test]
fn renaming_a_default_style_copy_keeps_the_fill_it_stores() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width":8, "height":8, "background":"transparent"})).unwrap();
    s.execute("style.presets.new", json!({"name":"Default Style (None)", "includeBlending":false, "effects":[], "fillOpacity":40})).unwrap();
    s.execute("style.presets.edit", json!({"action":"rename", "preset":"Default Style (None) 2", "name":"Clear"})).unwrap();
    s.execute("style.presets.apply", json!({"preset":"Clear"})).unwrap();
    let d = s.active().unwrap();
    let fill = d.doc.layer(d.active_layer.unwrap()).unwrap().fill_opacity;
    assert!((fill - 0.4).abs() < 1e-6, "renamed copy gave Fill {fill}");
}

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
